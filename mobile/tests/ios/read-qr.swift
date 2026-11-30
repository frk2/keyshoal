// Reads the QR codes in a PNG with Apple's Vision barcode reader and prints
// each payload on its own line. CI uses it to check that Apple's reader gets
// the exact setup code from the QR the Linux app draws
// (tests/fixtures/linux-setup-qr.png).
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
let payloads = (request.results ?? []).compactMap(\.payloadStringValue)
if payloads.isEmpty {
    FileHandle.standardError.write("No QR code found.\n".data(using: .utf8)!)
    exit(1)
}
for payload in payloads { print(payload) }
