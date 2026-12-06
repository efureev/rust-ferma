// Closes every window of a process (Accessibility): the windows a terminal opens
// or restores at start, so only the measured one is left.
//   swift close-windows.swift PID
import ApplicationServices
import Foundation

let app = AXUIElementCreateApplication(Int32(CommandLine.arguments[1])!)
var value: CFTypeRef?
AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value)
var closed = 0
for w in (value as? [AXUIElement]) ?? [] {
    var button: CFTypeRef?
    if AXUIElementCopyAttributeValue(w, kAXCloseButtonAttribute as CFString, &button) == .success {
        AXUIElementPerformAction(button as! AXUIElement, kAXPressAction as CFString)
        closed += 1
    }
}
print("closed \(closed)")
