import Foundation
import UIKit
import Vision

/// Hardware-accelerated Apple Vision Neural Engine Chinese+English OCR engine.
/// Produces normalized `[0..1]` top-left bounding boxes matching `cinema-server`'s
/// `/api/purify/classify-lines` schema for zero-false-positive gambling watermark removal on iOS & iPadOS.
enum BiroVisionOcr {
    private static let ocrQueue = DispatchQueue(label: "io.biro.cinema.vision.ocr", qos: .userInitiated)

    static func recognize(
        base64Image: String,
        crop: [Double]?,
        completion: @escaping ([[String: Any]]) -> Void
    ) {
        ocrQueue.async {
            let payload: String
            if let comma = base64Image.firstIndex(of: ",") {
                payload = String(base64Image[base64Image.index(after: comma)...])
            } else {
                payload = base64Image
            }

            guard let data = Data(base64Encoded: payload, options: .ignoreUnknownCharacters),
                  let image = UIImage(data: data),
                  let cgImage = image.cgImage else {
                completion([])
                return
            }

            let req = VNRecognizeTextRequest()
            req.recognitionLevel = .accurate
            req.recognitionLanguages = ["zh-Hans", "en-US"]
            req.usesLanguageCorrection = false

            // Convert top-left normalized crop [x0, y0, x1, y1] -> Vision bottom-left regionOfInterest
            if let c = crop, c.count == 4 {
                let x0 = max(0.0, min(1.0, c[0]))
                let y0 = max(0.0, min(1.0, c[1]))
                let x1 = max(x0 + 0.01, min(1.0, c[2]))
                let y1 = max(y0 + 0.01, min(1.0, c[3]))
                req.regionOfInterest = CGRect(x: x0, y: 1.0 - y1, width: x1 - x0, height: y1 - y0)
            }

            let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
            do {
                try handler.perform([req])
            } catch {
                completion([])
                return
            }

            guard let observations = req.results else {
                completion([])
                return
            }

            var lines: [[String: Any]] = []
            lines.reserveCapacity(observations.count)
            for obs in observations {
                guard let top = obs.topCandidates(1).first else { continue }
                let text = top.string.trimmingCharacters(in: .whitespacesAndNewlines)
                if text.isEmpty { continue }
                // Vision boundingBox uses bottom-left origin; convert to top-left normalized [0..1]
                let bb = obs.boundingBox
                let x0 = max(0.0, min(1.0, Double(bb.minX)))
                let x1 = max(0.0, min(1.0, Double(bb.maxX)))
                let y0 = max(0.0, min(1.0, Double(1.0 - bb.maxY)))
                let y1 = max(0.0, min(1.0, Double(1.0 - bb.minY)))
                if x1 > x0 && y1 > y0 {
                    lines.append([
                        "text": text,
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
