// On-device text recognition with Apple Vision, wrapped in a blocking C ABI
// for `ocr.rs`. build.rs compiles this file into the app's native library.
//
// The C entry point copies the encoded image before queueing work, so the
// caller's buffer only needs to outlive the call. One serial worker performs
// ImageIO validation and Vision recognition. Submitting newer work cancels the
// current VNRequest and makes every older generation return a cancellation
// error instead of a stale result.

import CoreGraphics
import Foundation
import ImageIO
import Vision

// Large images are downscaled rather than refused. These two bounds only stop
// absurd input: a huge file, or a small one that decodes into gigabytes.
private let maxEncodedBytes = 100 * 1024 * 1024
private let maxDecodedPixels = 200_000_000
private let maxRecognizedPixels = 40_000_000
// Keeps tall or wide captures legible: the short side isn't shrunk below this.
private let minShortSide = 1440.0

private struct Failure: Error, CustomStringConvertible {
    let description: String
}

private func message(_ error: Error) -> String {
    (error as? Failure)?.description ?? error.localizedDescription
}

private let cancelledError = Failure(description: "OCR was cancelled by a newer request.")

private final class Box<T>: @unchecked Sendable {
    var value: T?
}

/// ImageIO supplies dimensions in the encoded image's properties. Check them
/// before asking for a CGImage so a decompression bomb isn't decoded merely to
/// discover its size. The decoded image is checked again below.
private func dimension(_ value: Any?) throws -> Int {
    guard let number = value as? NSNumber else {
        throw Failure(description: "The image has no valid pixel dimensions.")
    }
    let value = number.doubleValue
    guard value.isFinite,
          value >= 1,
          value <= Double(maxDecodedPixels),
          value.rounded() == value
    else {
        throw Failure(description: "The image has invalid or excessive pixel dimensions.")
    }
    return Int(value)
}

private func checkPixelCount(width: Int, height: Int) throws {
    guard width > 0, height > 0 else {
        throw Failure(description: "The image has invalid pixel dimensions.")
    }
    let (pixels, overflow) = width.multipliedReportingOverflow(by: height)
    guard !overflow, pixels <= maxDecodedPixels else {
        throw Failure(description: "That image is larger than 200 megapixels.")
    }
}

private struct PreparedImage {
    let image: CGImage
    let orientation: CGImagePropertyOrientation
    /// Zeros unless the image was downscaled.
    var stats = [UInt64](repeating: 0, count: 6)
}

/// 1 means the image is used as it is.
private func downscale(width: Int, height: Int, maxEdge: Int) -> Double {
    let long = Double(max(width, height))
    let short = Double(min(width, height))
    let byEdge = max(Double(maxEdge) / long, min(Double(maxEdge), minShortSide) / short)
    let byPixels = (Double(maxRecognizedPixels) / (long * short)).squareRoot()
    return min(1, byEdge, byPixels)
}

/// Grayscale on white (transparent text would otherwise vanish into black),
/// with the darkest and lightest 1% stretched to black and white.
private func highContrastGray(_ image: CGImage) throws -> CGImage {
    let width = image.width
    let height = image.height
    guard let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue
    ), let data = context.data else {
        throw Failure(description: "Couldn't allocate memory to shrink the image.")
    }
    let bounds = CGRect(x: 0, y: 0, width: width, height: height)
    context.setFillColor(gray: 1, alpha: 1)
    context.fill(bounds)
    context.interpolationQuality = .high
    context.draw(image, in: bounds)

    let pixels = data.bindMemory(to: UInt8.self, capacity: width * height)
    var histogram = [Int](repeating: 0, count: 256)
    for index in 0..<(width * height) { histogram[Int(pixels[index])] += 1 }
    func level(from levels: [Int]) -> Int {
        var seen = 0
        for value in levels {
            seen += histogram[value]
            if seen > width * height / 100 { return value }
        }
        return levels.last ?? 0
    }
    let low = level(from: Array(0...255))
    let high = level(from: Array((0...255).reversed()))
    // A nearly flat image would only have its noise amplified.
    if high - low > 48 {
        let table = (0...255).map { UInt8(min(255, max(0, ($0 - low) * 255 / (high - low)))) }
        for index in 0..<(width * height) { pixels[index] = table[Int(pixels[index])] }
    }
    guard let result = context.makeImage() else {
        throw Failure(description: "Couldn't shrink the image.")
    }
    return result
}

private func pngSize(_ image: CGImage) -> Int {
    let data = NSMutableData()
    guard let destination = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)
    else { return 0 }
    CGImageDestinationAddImage(destination, image, nil)
    return CGImageDestinationFinalize(destination) ? data.length : 0
}

/// Validates and decodes only frame zero. In particular, a copied file URL
/// never reaches this function as an image: ImageIO rejects those bytes.
private func prepareImage(_ data: Data, maxEdge: Int) throws -> PreparedImage {
    let sourceOptions = [kCGImageSourceShouldCache: false] as CFDictionary
    guard let source = CGImageSourceCreateWithData(data as CFData, sourceOptions),
          CGImageSourceGetCount(source) > 0
    else {
        throw Failure(description: "Those bytes aren't a readable image.")
    }

    guard let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [String: Any]
    else {
        throw Failure(description: "The image's first frame has no readable properties.")
    }
    let width = try dimension(properties[kCGImagePropertyPixelWidth as String])
    let height = try dimension(properties[kCGImagePropertyPixelHeight as String])
    try checkPixelCount(width: width, height: height)

    let orientation: CGImagePropertyOrientation
    if let raw = (properties[kCGImagePropertyOrientation as String] as? NSNumber)?.uint32Value {
        guard let parsed = CGImagePropertyOrientation(rawValue: raw) else {
            throw Failure(description: "The image has an invalid EXIF orientation.")
        }
        orientation = parsed
    } else {
        orientation = .up
    }

    let scale = downscale(width: width, height: height, maxEdge: maxEdge)
    if scale < 1 {
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: Int((Double(max(width, height)) * scale).rounded()),
            kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary
        guard let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else {
            throw Failure(description: "The image's first frame couldn't be decoded.")
        }
        let gray = try highContrastGray(small)
        var prepared = PreparedImage(image: gray, orientation: orientation)
        prepared.stats = [
            data.count, pngSize(gray), width, height, gray.width, gray.height,
        ].map { UInt64($0) }
        return prepared
    }

    let imageOptions = [
        kCGImageSourceShouldCache: false,
        kCGImageSourceShouldCacheImmediately: false,
    ] as CFDictionary
    guard let image = CGImageSourceCreateImageAtIndex(source, 0, imageOptions) else {
        throw Failure(description: "The image's first frame couldn't be decoded.")
    }
    try checkPixelCount(width: image.width, height: image.height)
    return PreparedImage(image: image, orientation: orientation)
}

private func localeCandidates(_ identifier: String) -> [String] {
    // Keyword preferences don't change Vision's recognition language. Vision
    // uses BCP-47 hyphens rather than Locale's underscores.
    let rawBase = identifier.split(separator: "@", maxSplits: 1).first.map(String.init) ?? identifier
    let base = rawBase.replacingOccurrences(of: "_", with: "-")
    var candidates = [base]

    func append(_ candidate: String?) {
        guard let candidate, !candidate.isEmpty,
              !candidates.contains(where: {
                  $0.caseInsensitiveCompare(candidate) == .orderedSame
              })
        else { return }
        candidates.append(candidate)
    }

    if #available(macOS 13.0, *) {
        let language = Locale.Language(identifier: base)
        let code = language.languageCode?.identifier
        let script = language.script?.identifier
        let region = language.region?.identifier
        if let code {
            append([code, script, region].compactMap { $0 }.joined(separator: "-"))
            append([code, region].compactMap { $0 }.joined(separator: "-"))
            append([code, script].compactMap { $0 }.joined(separator: "-"))
            append(code)
        }
    } else {
        // This canonicalization also infers Chinese scripts: zh_CN becomes
        // zh-Hans and zh_TW becomes zh-Hant, matching Vision's identifiers.
        append(
            Locale.canonicalLanguageIdentifier(from: rawBase)
                .replacingOccurrences(of: "_", with: "-")
        )
    }
    return candidates
}

/// Uses the current locale only when the selected Vision revision lists it.
/// Otherwise en-US must be supported; silently selecting an arbitrary first
/// language would make recognition depend on framework ordering.
private func preferredRecognitionLanguage(current: String, supported: [String]) -> String? {
    for candidate in localeCandidates(current) {
        if let match = supported.first(where: {
            $0.caseInsensitiveCompare(candidate) == .orderedSame
        }) {
            return match
        }
    }
    return supported.first(where: { $0.caseInsensitiveCompare("en-US") == .orderedSame })
}

private struct Fragment {
    let text: String
    let box: CGRect
    let originalIndex: Int

    var middleY: CGFloat { box.midY }
    var height: CGFloat { box.height }
}

private struct Row {
    var fragments: [Fragment]
    var middleYSum: CGFloat
    var heightSum: CGFloat

    var middleY: CGFloat { middleYSum / CGFloat(fragments.count) }
    var height: CGFloat { heightSum / CGFloat(fragments.count) }

    init(fragment: Fragment) {
        fragments = [fragment]
        middleYSum = fragment.middleY
        heightSum = fragment.height
    }

    mutating func append(_ fragment: Fragment) {
        fragments.append(fragment)
        middleYSum += fragment.middleY
        heightSum += fragment.height
    }
}

/// Vision's observation order isn't a reading-order guarantee. Group nearby
/// vertical centres into rows, then read each row left-to-right. This is
/// deliberately best effort: it does not promise to reconstruct columns.
private func orderedText(_ fragments: [Fragment]) -> String {
    let byVerticalPosition = fragments.sorted { left, right in
        if left.middleY != right.middleY { return left.middleY > right.middleY }
        if left.box.minX != right.box.minX { return left.box.minX < right.box.minX }
        return left.originalIndex < right.originalIndex
    }

    var rows: [Row] = []
    for fragment in byVerticalPosition {
        if !rows.isEmpty {
            let threshold = max(rows[rows.count - 1].height, fragment.height) * 0.5
            if abs(rows[rows.count - 1].middleY - fragment.middleY) <= threshold {
                rows[rows.count - 1].append(fragment)
                continue
            }
        }
        rows.append(Row(fragment: fragment))
    }

    rows.sort { left, right in
        if left.middleY != right.middleY { return left.middleY > right.middleY }
        return left.fragments[0].originalIndex < right.fragments[0].originalIndex
    }
    return rows.map { row in
        row.fragments.sorted { left, right in
            if left.box.minX != right.box.minX { return left.box.minX < right.box.minX }
            return left.originalIndex < right.originalIndex
        }
        .map(\.text)
        .joined(separator: " ")
    }
    .joined(separator: "\n")
}

private final class Coordinator: @unchecked Sendable {
    private let queue: DispatchQueue
    /// Whether a newer request cancels older ones. True for what the user is
    /// waiting on; false for queued background work, which must all finish.
    private let supersedes: Bool
    private let lock = NSLock()
    private var generation: UInt64 = 0
    private var activeRequest: VNRecognizeTextRequest?
    private var activeGeneration: UInt64?

    init(label: String, qos: DispatchQoS, supersedes: Bool) {
        queue = DispatchQueue(label: label, qos: qos)
        self.supersedes = supersedes
    }

    /// Blocks the calling thread, never Vision's serial worker. The Data value
    /// owns a copy of the C input, including while it waits behind older work.
    func recognize(_ data: Data, maxEdge: Int) throws -> (String, [UInt64]) {
        let ticket = nextGeneration()
        let done = DispatchSemaphore(value: 0)
        let result = Box<Result<(String, [UInt64]), Error>>()
        queue.async {
            // Drains ImageIO/Vision temporaries on every request, including
            // malformed input and cancellation paths.
            autoreleasepool {
                result.value = Result {
                    try self.perform(data, maxEdge: maxEdge, generation: ticket)
                }
                done.signal()
            }
        }
        done.wait()
        guard let value = result.value else {
            throw Failure(description: "Vision finished without a result.")
        }
        return try value.get()
    }

    private func nextGeneration() -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        if supersedes {
            generation &+= 1
            activeRequest?.cancel()
        }
        return generation
    }

    func cancel() {
        lock.lock()
        defer { lock.unlock() }
        generation &+= 1
        activeRequest?.cancel()
    }

    private func isCurrent(_ ticket: UInt64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return ticket == generation
    }

    private func checkCurrent(_ ticket: UInt64) throws {
        guard isCurrent(ticket) else { throw cancelledError }
    }

    private func install(_ request: VNRecognizeTextRequest, generation ticket: UInt64) throws {
        lock.lock()
        defer { lock.unlock() }
        guard ticket == generation else { throw cancelledError }
        activeRequest = request
        activeGeneration = ticket
    }

    private func remove(_ request: VNRecognizeTextRequest, generation ticket: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        if activeGeneration == ticket, activeRequest === request {
            activeRequest = nil
            activeGeneration = nil
        }
    }

    private func perform(
        _ data: Data, maxEdge: Int, generation ticket: UInt64
    ) throws -> (String, [UInt64]) {
        guard !data.isEmpty else {
            throw Failure(description: "There is no image data to read.")
        }
        guard data.count <= maxEncodedBytes else {
            throw Failure(description: "That image is larger than 100 MiB.")
        }

        try checkCurrent(ticket)
        let prepared = try prepareImage(data, maxEdge: maxEdge)
        try checkCurrent(ticket)

        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        // Preserve code and identifiers rather than asking Vision to spell-
        // correct them. No additional cleanup is applied to its candidates.
        request.usesLanguageCorrection = false

        let supported: [String]
        do {
            // Uses this request's selected revision and recognition level.
            supported = try request.supportedRecognitionLanguages()
        } catch {
            throw Failure(description: "Vision couldn't list its OCR languages: \(message(error))")
        }
        guard let language = preferredRecognitionLanguage(
            current: Locale.current.identifier,
            supported: supported
        ) else {
            throw Failure(
                description: "This Vision revision supports neither the current locale nor en-US."
            )
        }
        request.recognitionLanguages = [language]

        try install(request, generation: ticket)
        defer { remove(request, generation: ticket) }

        let handler = VNImageRequestHandler(
            cgImage: prepared.image,
            orientation: prepared.orientation,
            options: [:]
        )
        do {
            try handler.perform([request])
        } catch {
            // A newer generation cancels this request. Report that fact rather
            // than Vision's less useful implementation-specific cancellation.
            if !isCurrent(ticket) { throw cancelledError }
            throw Failure(description: "Apple Vision couldn't read the image: \(message(error))")
        }
        let observations = request.results ?? []
        let fragments = observations.enumerated().compactMap { index, observation -> Fragment? in
            guard let text = observation.topCandidates(1).first?.string, !text.isEmpty else {
                return nil
            }
            return Fragment(text: text, box: observation.boundingBox, originalIndex: index)
        }
        // Empty text is a successful, distinct "no recognized text" outcome.
        let text = orderedText(fragments)
        // Check after ordering too: a newer submission during sorting must not
        // return the old generation's text. UI sequencing remains the final
        // guard for a request submitted just after this linearization point.
        try checkCurrent(ticket)
        return (text, prepared.stats)
    }
}

private let interactive = Coordinator(
    label: "app.mouthpiece.vision-ocr", qos: .userInitiated, supersedes: true)
private let background = Coordinator(
    label: "app.mouthpiece.vision-ocr.background", qos: .utility, supersedes: false)

private func export(
    _ string: String,
    to outBytes: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>,
    length outLength: UnsafeMutablePointer<Int>
) {
    let bytes = Array(string.utf8)
    // A non-null allocation even for empty successful text keeps ownership
    // simple; its explicit length, not a NUL terminator, defines the string.
    let pointer = UnsafeMutablePointer<UInt8>.allocate(capacity: max(bytes.count, 1))
    if !bytes.isEmpty {
        pointer.update(from: bytes, count: bytes.count)
    }
    outBytes.pointee = pointer
    outLength.pointee = bytes.count
}

/// Recognizes `length` encoded image bytes. On success, `outBytes` is UTF-8
/// text (possibly empty); on failure it is a UTF-8 error message. Either way,
/// release it with `mp_vision_ocr_free`. Embedded NULs are preserved.
///
/// Images whose longest side exceeds `maxEdge` are downscaled first, and
/// `outStats` (six values) receives bytes before and after, then both sizes.
/// `queued` runs on the lane that newer requests don't cancel.
///
/// This function blocks until the request finishes or is superseded. Call it
/// from a worker thread, not the app's main thread.
@_cdecl("mp_vision_ocr_recognize")
public func mpVisionOcrRecognize(
    _ bytes: UnsafePointer<UInt8>?,
    _ length: Int,
    _ maxEdge: Int,
    _ queued: Bool,
    _ outStats: UnsafeMutablePointer<UInt64>?,
    _ outBytes: UnsafeMutablePointer<UnsafeMutablePointer<UInt8>?>?,
    _ outLength: UnsafeMutablePointer<Int>?
) -> Bool {
    guard let outBytes, let outLength else { return false }
    outBytes.pointee = nil
    outLength.pointee = 0

    func finish(_ result: Result<String, Error>) -> Bool {
        switch result {
        case .success(let text):
            export(text, to: outBytes, length: outLength)
            return true
        case .failure(let error):
            export(message(error), to: outBytes, length: outLength)
            return false
        }
    }

    guard length > 0 else {
        return finish(.failure(Failure(description: "There is no image data to read.")))
    }
    guard length <= maxEncodedBytes else {
        return finish(.failure(Failure(description: "That image is larger than 100 MiB.")))
    }
    guard let bytes else {
        return finish(.failure(Failure(description: "The image buffer is missing.")))
    }

    // Copy before returning control to Rust or enqueueing asynchronous work.
    let data = Data(bytes: bytes, count: length)
    return finish(Result {
        let (text, stats) = try (queued ? background : interactive)
            .recognize(data, maxEdge: maxEdge)
        outStats?.update(from: stats, count: stats.count)
        return text
    })
}

/// Cancels active and queued work without submitting another OCR request.
@_cdecl("mp_vision_ocr_cancel")
public func mpVisionOcrCancel() {
    interactive.cancel()
}

/// Frees either a text or error buffer returned by `mp_vision_ocr_recognize`.
@_cdecl("mp_vision_ocr_free")
public func mpVisionOcrFree(_ pointer: UnsafeMutablePointer<UInt8>?) {
    pointer?.deallocate()
}
