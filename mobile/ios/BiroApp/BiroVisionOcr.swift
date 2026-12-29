import Foundation
import UIKit
import CoreImage
import ImageIO
import Vision

/// Hardware-accelerated Apple Vision Neural Engine Chinese+English OCR engine.
/// Produces normalized `[0..1]` top-left bounding boxes matching `cinema-server`'s
/// `/api/purify/classify-lines` schema for zero-false-positive gambling watermark removal on iOS & iPadOS.
enum BiroVisionOcr {
    private static let ocrQueue = DispatchQueue(label: "io.biro.cinema.vision.ocr", qos: .userInitiated)
    private static let ciContext = CIContext(options: [.useSoftwareRenderer: false])
    private static let admission = NSLock()
    private static var inFlight = false
    private static let maxEncoded = 2_800_000
    private static let maxBytes = 2 * 1024 * 1024
    private static let maxAxis = 2048
    private static let maxPixels = 2_097_152

    private static func tryBegin() -> Bool {
        admission.lock()
        defer { admission.unlock() }
        guard !inFlight else { return false }
        inFlight = true
        return true
    }

    private static func release() {
        admission.lock()
        inFlight = false
        admission.unlock()
    }

    private static func boostContrast(_ cgImage: CGImage) -> CGImage {
        let ciImage = CIImage(cgImage: cgImage)
        guard let filter = CIFilter(name: "CIColorControls") else {
            return cgImage
        }
        filter.setValue(ciImage, forKey: kCIInputImageKey)
        filter.setValue(1.32, forKey: kCIInputContrastKey)
        guard let output = filter.outputImage,
              let rendered = ciContext.createCGImage(output, from: ciImage.extent) else {
            return cgImage
        }
        return rendered
    }

    static func recognize(
        base64Image: String,
        crop: [Double]?,
        completion: @escaping ([[String: Any]]?) -> Void
    ) {
        // Nil means unavailable/busy/error, not successful "no text".
        guard base64Image.utf8.count <= maxEncoded, tryBegin() else { completion(nil); return }
        ocrQueue.async {
            defer { release() }
            autoreleasepool {
            let payload: String
            if let comma = base64Image.firstIndex(of: ",") {
                payload = String(base64Image[base64Image.index(after: comma)...])
            } else {
                payload = base64Image
            }

            let options = [kCGImageSourceShouldCache as String: false] as CFDictionary
            guard !payload.isEmpty, payload.utf8.count <= maxEncoded,
                  let data = Data(base64Encoded: payload, options: []),
                  !data.isEmpty, data.count <= maxBytes,
                  let source = CGImageSourceCreateWithData(data as CFData, options),
                  CGImageSourceGetCount(source) == 1,
                  let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, options) as? [String: Any],
                  let width = (properties[kCGImagePropertyPixelWidth as String] as? NSNumber)?.intValue,
                  let height = (properties[kCGImagePropertyPixelHeight as String] as? NSNumber)?.intValue,
                  width > 0, height > 0, width <= maxAxis, height <= maxAxis,
                  width * height <= maxPixels,
                  let cgImage = CGImageSourceCreateImageAtIndex(source, 0, options),
                  cgImage.width == width, cgImage.height == height else {
                completion(nil)
                return
            }

            var workingCG = cgImage
            var cropX0: Double = 0.0
            var cropY0: Double = 0.0
            var cropW: Double = 1.0
            var cropH: Double = 1.0
            let hasCrop = (crop?.count == 4)

            // Physically crop before Vision to cut pixel work by ~70% and avoid ROI quirks
            if let c = crop {
                guard c.count == 4, c.allSatisfy({ $0.isFinite && (0.0...1.0).contains($0) }),
                      c[2] > c[0], c[3] > c[1] else { completion(nil); return }
                let x0 = c[0]
                let y0 = c[1]
                let x1 = c[2]
                let y1 = c[3]

                let imgW = Double(cgImage.width)
                let imgH = Double(cgImage.height)
                let px = floor(x0 * imgW)
                let py = floor(y0 * imgH)
                let pw = max(1.0, min(imgW - px, ceil((x1 - x0) * imgW)))
                let ph = max(1.0, min(imgH - py, ceil((y1 - y0) * imgH)))
                let pixelRect = CGRect(x: px, y: py, width: pw, height: ph)

                guard let cropped = cgImage.cropping(to: pixelRect),
                      cropped.width > 0, cropped.height > 0 else { completion(nil); return }
                workingCG = cropped
                cropX0 = px / imgW
                cropY0 = py / imgH
                cropW = Double(cropped.width) / imgW
                cropH = Double(cropped.height) / imgH
            }

            // Fast GPU contrast boost so low-contrast / semi-transparent watermarks pop out
            let enhancedCG = boostContrast(workingCG)

            let req = VNRecognizeTextRequest()
            req.recognitionLevel = hasCrop ? .accurate : .fast
            req.recognitionLanguages = ["zh-Hans", "en-US"]
            req.usesLanguageCorrection = false
            req.minimumTextHeight = 0.018

            let handler = VNImageRequestHandler(cgImage: enhancedCG, options: [:])
            do {
                try handler.perform([req])
            } catch {
                completion(nil)
                return
            }

            guard let observations = req.results else {
                completion(nil)
                return
            }

            var lines: [[String: Any]] = []
            lines.reserveCapacity(min(observations.count, 512))
            for obs in observations.prefix(512) {
                guard let top = obs.topCandidates(1).first else { continue }
                let text = top.string.trimmingCharacters(in: .whitespacesAndNewlines)
                if text.isEmpty { continue }
                // Vision boundingBox uses bottom-left origin in cropped space;
                // convert to top-left normalized [0..1] and map back into full-frame coordinates.
                let bb = obs.boundingBox
                let localX0 = Double(bb.minX)
                let localX1 = Double(bb.maxX)
                let localY0 = Double(1.0 - bb.maxY)
                let localY1 = Double(1.0 - bb.minY)

                let x0 = max(0.0, min(1.0, cropX0 + localX0 * cropW))
                let x1 = max(0.0, min(1.0, cropX0 + localX1 * cropW))
                let y0 = max(0.0, min(1.0, cropY0 + localY0 * cropH))
                let y1 = max(0.0, min(1.0, cropY0 + localY1 * cropH))
                if x1 > x0 && y1 > y0 {
                    lines.append([
                        "text": String(text.prefix(512)),
                        "x0": x0,
                        "y0": y0,
                        "x1": x1,
                        "y1": y1
                    ])
                }
            }
            completion(lines)
            }
        }
    }
}
