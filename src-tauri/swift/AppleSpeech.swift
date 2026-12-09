// macOS's on-device speech recognition (SpeechAnalyzer + SpeechTranscriber,
// macOS 26 and later), wrapped in blocking C functions for `apple_speech.rs`.
// build.rs compiles this file into a static library linked into the app.
//
// Each function blocks its calling thread until the async work is done,
// so never call one from the main thread.

import AVFoundation
import Foundation
import Speech

private final class Box<T>: @unchecked Sendable {
    var value: T?
}

private func blocking<T>(_ body: @escaping @Sendable () async -> T) -> T {
    let done = DispatchSemaphore(value: 0)
    let box = Box<T>()
    Task.detached(priority: .userInitiated) {
        box.value = await body()
        done.signal()
    }
    done.wait()
    return box.value!
}

private struct Failure: Error, CustomStringConvertible {
    let description: String
}

private func message(_ error: Error) -> String {
    (error as? Failure)?.description ?? error.localizedDescription
}

/// The user's own locale when it's English and Apple supports it, else
/// US English (Mouthpiece's pipeline is English-only).
@available(macOS 26.0, *)
private func speechLocale() async -> Locale? {
    let current = Locale.current
    if current.language.languageCode == .english,
       let locale = await SpeechTranscriber.supportedLocale(equivalentTo: current)
    {
        return locale
    }
    return await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US"))
}

@available(macOS 26.0, *)
private func transcriber(_ locale: Locale) -> SpeechTranscriber {
    SpeechTranscriber(locale: locale, preset: .transcription)
}

/// 0: not available on this Mac (macOS before 26, or no Apple Intelligence
/// speech support), 1: English isn't supported, 2: supported but the model
/// isn't downloaded, 3: downloading, 4: ready.
@_cdecl("mp_apple_speech_status")
public func mpAppleSpeechStatus() -> Int32 {
    guard #available(macOS 26.0, *), SpeechTranscriber.isAvailable else { return 0 }
    return blocking {
        guard let locale = await speechLocale() else { return 1 }
        switch await AssetInventory.status(forModules: [transcriber(locale)]) {
        case .unsupported: return 1
        case .supported: return 2
        case .downloading: return 3
        case .installed: return 4
        @unknown default: return 1
        }
    }
}

private final class InstallProgress: @unchecked Sendable {
    let lock = NSLock()
    var progress: Progress?
}

private let install = InstallProgress()

/// Downloads the model for the speech locale. Returns nil when it's
/// installed, else an error message to free with `mp_apple_speech_free`.
@_cdecl("mp_apple_speech_install")
public func mpAppleSpeechInstall() -> UnsafeMutablePointer<CChar>? {
    guard #available(macOS 26.0, *) else {
        return strdup("Apple's speech recognition needs macOS 26 or later.")
    }
    let error: String? = blocking {
        do {
            guard let locale = await speechLocale() else {
                throw Failure(description: "Apple's speech recognition doesn't support English on this Mac.")
            }
            if let request = try await AssetInventory.assetInstallationRequest(
                supporting: [transcriber(locale)])
            {
                install.lock.withLock { install.progress = request.progress }
                try await request.downloadAndInstall()
            }
            return nil
        } catch {
            return message(error)
        }
    }
    install.lock.withLock { install.progress = nil }
    return error.map { strdup($0) }
}

/// Progress of the download `mp_apple_speech_install` is running, 0 to 1.
@_cdecl("mp_apple_speech_install_progress")
public func mpAppleSpeechInstallProgress() -> Double {
    install.lock.withLock { install.progress?.fractionCompleted ?? 0 }
}

/// Transcribes `count` samples of 16 kHz mono audio. `terms` is a
/// newline-separated list of words to expect (may be null). Returns true
/// with the transcript in `out`, or false with an error message in `out`;
/// either way free `out` with `mp_apple_speech_free`.
@_cdecl("mp_apple_speech_transcribe")
public func mpAppleSpeechTranscribe(
    _ samples: UnsafePointer<Float>,
    _ count: Int,
    _ terms: UnsafePointer<CChar>?,
    _ out: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>
) -> Bool {
    guard #available(macOS 26.0, *) else {
        out.pointee = strdup("Apple's speech recognition needs macOS 26 or later.")
        return false
    }
    guard count > 0,
          let format = AVAudioFormat(
              commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false),
          let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count))
    else {
        out.pointee = strdup("no audio to transcribe")
        return false
    }
    buffer.frameLength = AVAudioFrameCount(count)
    buffer.floatChannelData![0].update(from: samples, count: count)
    let words = terms.map { String(cString: $0) }?
        .split(separator: "\n").map(String.init) ?? []

    let result: Result<String, Failure> = blocking {
        do {
            return .success(try await transcribe(buffer, words))
        } catch {
            return .failure(Failure(description: message(error)))
        }
    }
    switch result {
    case .success(let text):
        out.pointee = strdup(text)
        return true
    case .failure(let error):
        out.pointee = strdup(error.description)
        return false
    }
}

@available(macOS 26.0, *)
private func transcribe(_ buffer: AVAudioPCMBuffer, _ words: [String]) async throws -> String {
    guard let locale = await speechLocale() else {
        throw Failure(description: "Apple's speech recognition doesn't support English on this Mac.")
    }
    let module = transcriber(locale)
    guard await AssetInventory.status(forModules: [module]) == .installed else {
        throw Failure(
            description: "Apple's speech model isn't downloaded yet. Download it in Settings → Voice.")
    }
    let input = try await convert(buffer, for: module)

    let analyzer = SpeechAnalyzer(
        modules: [module],
        options: .init(priority: .userInitiated, modelRetention: .lingering))
    if !words.isEmpty {
        let context = AnalysisContext()
        context.contextualStrings[.general] = words
        try await analyzer.setContext(context)
    }
    let collect = Task { () throws -> [String] in
        var parts: [String] = []
        for try await result in module.results where result.isFinal {
            parts.append(String(result.text.characters))
        }
        return parts
    }
    let (stream, feed) = AsyncStream<AnalyzerInput>.makeStream()
    feed.yield(AnalyzerInput(buffer: input))
    feed.finish()
    do {
        _ = try await analyzer.analyzeSequence(stream)
        try await analyzer.finalizeAndFinishThroughEndOfInput()
    } catch {
        collect.cancel()
        throw error
    }
    return try await collect.value
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
        .joined(separator: " ")
}

/// `buffer` in the format the transcriber wants (16 kHz 16-bit, today).
@available(macOS 26.0, *)
private func convert(_ buffer: AVAudioPCMBuffer, for module: SpeechTranscriber) async throws
    -> AVAudioPCMBuffer
{
    guard let target = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [module]),
          target != buffer.format
    else { return buffer }
    guard let converter = AVAudioConverter(from: buffer.format, to: target) else {
        throw Failure(description: "can't convert audio to \(target)")
    }
    let ratio = target.sampleRate / buffer.format.sampleRate
    let capacity = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 1024
    guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else {
        throw Failure(description: "can't allocate audio buffer")
    }
    let source = Box<AVAudioPCMBuffer>()
    source.value = buffer
    var failure: NSError?
    let status = converter.convert(to: output, error: &failure) { _, inputStatus in
        guard let next = source.value else {
            inputStatus.pointee = .endOfStream
            return nil
        }
        source.value = nil
        inputStatus.pointee = .haveData
        return next
    }
    if status == .error {
        throw Failure(description: "audio conversion failed: \(failure?.localizedDescription ?? "unknown")")
    }
    return output
}

@_cdecl("mp_apple_speech_free")
public func mpAppleSpeechFree(_ pointer: UnsafeMutablePointer<CChar>?) {
    free(pointer)
}
