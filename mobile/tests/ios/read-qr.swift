// Reads the QR codes in a PNG with Apple's Vision barcode reader and prints
// each distinct payload on its own line (Vision can report one code twice).
// CI uses it to check that Apple's reader gets the exact setup code from the
// QR the Linux app draws (tests/fixtures/linux-setup-qr.png).
//   swift mobile/tests/ios/read-qr.swift <image.png>
import Foundation
import Vision

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write("usage: read-qr.swift <image.png>\n".data(using: .utf8)!)
    exit(2)
}
let request = VNDetectBarcodesRequest()
request.symbologies = [.qr]
let handler = VNImageRequestHandler(url: URL(fileURLWithPath: CommandLine.arguments[1]))
do {
    try handler.perform([request])
} catch {
    FileHandle.standardError.write("Vision failed: \(error)\n".data(using: .utf8)!)
    exit(1)
}
var payloads: [String] = []
for payload in (request.results ?? []).compactMap(\.payloadStringValue) where !payloads.contains(payload) {
    payloads.append(payload)
}
if payloads.isEmpty {
    FileHandle.standardError.write("No QR code found.\n".data(using: .utf8)!)
    exit(1)
}
for payload in payloads { print(payload) }
