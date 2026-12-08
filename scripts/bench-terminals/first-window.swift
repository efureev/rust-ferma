// Starts a program and prints the milliseconds until its first window is on the screen
// (a window of the normal layer, taller than 100 pt), then holds it FIRST_WINDOW_HOLD ms
// (1500 by default) and stops it. Its stderr goes on to ours.
//   first-window PROGRAM [ARGS...]
// startup.py compiles it with swiftc: run by the swift interpreter it would poll slower.
import CoreGraphics
import Foundation

let args = CommandLine.arguments
let process = Process()
process.executableURL = URL(fileURLWithPath: args[1])
process.arguments = Array(args.dropFirst(2))
process.standardOutput = FileHandle.nullDevice
let start = DispatchTime.now().uptimeNanoseconds
try! process.run()
let pid = process.processIdentifier
var shown = -1.0
while shown < 0 && DispatchTime.now().uptimeNanoseconds - start < 10_000_000_000 {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    for w in list where (w[kCGWindowOwnerPID as String] as? Int32) == pid && (w[kCGWindowLayer as String] as? Int) == 0 {
        if let b = w[kCGWindowBounds as String] as? [String: Any], let h = b["Height"] as? Double, h > 100 {
            shown = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
        }
    }
    if shown < 0 { usleep(500) }
}
print(String(format: "window %.1f", shown))
fflush(stdout)
let hold = ProcessInfo.processInfo.environment["FIRST_WINDOW_HOLD"].flatMap { UInt32($0) } ?? 1500
usleep(hold * 1000)
process.terminate()
process.waitUntilExit()
