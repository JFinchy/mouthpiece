# Screenshot compression: library comparison

2026-12-27. Input: four synthetic 2880x1800 screenshots rendered with Playwright
WebKit (light settings UI, dark code, gradient dashboard, noisy photo page). No
real screen captures.

## Decision

- Quantize to 256 colours with `color_quant` (NeuQuant, MIT), sample factor 30,
  then pack with `oxipng` (MIT) preset 0. Output stays PNG.
- Check the result: SSIM of luma over 8x8 blocks. If the worst 1% of blocks is
  below 0.97, discard it and use lossless `oxipng` instead (photos).
- Use the result only if it is meaningfully smaller than the input.

## Results for the chosen settings

| Sample | Original | Result | Time | Worst-1% SSIM |
|---|---|---|---|---|
| settings, light | 384 KB | 120 KB | 332 ms | 1.000 |
| code, dark | 1400 KB | 463 KB | 434 ms | 0.999 |
| dashboard | 1457 KB | 266 KB | 382 ms | 0.988 |
| photo page | 4674 KB | rejected (513 KB) | 860 ms | 0.624 |

`oxipng` preset 2 packs up to 20% smaller (dashboard) but takes 3 to 10 times as
long to pack.

## Others tried (preset 2 packing)

- Lossless `oxipng` alone: 36-58% smaller.
- `quantette` (MIT/Apache): 73-94% smaller, but slight shade shifts on light UI;
  its worst-1% score there was 0.914. Dithering made files larger.
- `exoquant` (MIT): close to NeuQuant, slower.
- `imagequant` (GPL, reference only, not shippable): 71-83% smaller. NeuQuant is
  close enough that we don't need it.
- ImageIO via `sips` at quality 80: JPEG was larger than PNG for UI. HEIC and
  AVIF were small, but too many apps can't paste them.

## Not yet covered

- Real `screencapture` PNGs carry a display colour profile (`iCCP`) and DPI
  (`pHYs`). The quantized PNG must copy both, or colours and paste size change.
  Alpha (window shadows) must survive too; the test ran on opaque RGB only.
- Times are from a standalone release build on this Mac, one run each.
- The photo fallback (lossless, preset 0) takes 955 ms in a release build and saves 22%.
- A `tauri dev` build takes 4 to 5 seconds, because the app crate is unoptimised.
