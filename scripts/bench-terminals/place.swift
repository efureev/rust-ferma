// Moves and sizes the first window of a process (Accessibility).
//   swift place.swift PID X Y WIDTH HEIGHT
import ApplicationServices
import Foundation

let args = CommandLine.arguments
let pid = Int32(args[1])!
var point = CGPoint(x: Double(args[2])!, y: Double(args[3])!)
var size = CGSize(width: Double(args[4])!, height: Double(args[5])!)
let app = AXUIElementCreateApplication(pid)
var value: CFTypeRef?
guard AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value) == .success,
      let windows = value as? [AXUIElement], let w = windows.first else {
    print("no window (is Accessibility allowed for this terminal?)")
    exit(1)
}
AXUIElementSetAttributeValue(w, kAXSizeAttribute as CFString, AXValueCreate(.cgSize, &size)!)
AXUIElementSetAttributeValue(w, kAXPositionAttribute as CFString, AXValueCreate(.cgPoint, &point)!)
var sv: CFTypeRef?
AXUIElementCopyAttributeValue(w, kAXSizeAttribute as CFString, &sv)
var got = CGSize.zero
AXValueGetValue(sv as! AXValue, .cgSize, &got)
print("\(Int(got.width))x\(Int(got.height))")
