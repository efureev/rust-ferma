// The floor of startup.py: an AppKit app that only opens an empty window, of the frame
// size given (Ferma's saved frame), 960x652 otherwise.
//   empty-window [WIDTH HEIGHT]
import AppKit

let args = CommandLine.arguments
let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
var frame = NSRect(x: 200, y: 200, width: 960, height: 652)
if args.count == 3, let w = Double(args[1]), let h = Double(args[2]) {
    frame.size = NSSize(width: w, height: h)
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(
    contentRect: NSWindow.contentRect(forFrameRect: frame, styleMask: style), styleMask: style,
    backing: .buffered, defer: false)
window.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)
app.run()
