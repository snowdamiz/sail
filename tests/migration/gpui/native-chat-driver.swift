import AppKit
import ApplicationServices
import Carbon.HIToolbox
import Foundation
import ImageIO

let windowTitle = "Sail"
let clock = ContinuousClock()

struct DriverError: LocalizedError {
    let message: String
    init(_ message: String) { self.message = message }
    var errorDescription: String? { message }
}

func checkClipboardWrite(_ expected: String?, action: () throws -> Void) throws {
    guard let expected else { try action(); return }
    let board = NSPasteboard.general
    let originalChange = board.changeCount
    let saved: [NSPasteboardItem] = try (board.pasteboardItems ?? []).map { item in
        let copy = NSPasteboardItem()
        for type in item.types {
            guard let data = item.data(forType: type), copy.setData(data, forType: type) else {
                throw DriverError("Could not preserve clipboard before fixture copy")
            }
        }
        return copy
    }
    guard board.changeCount == originalChange else {
        throw DriverError("Clipboard changed before the fixture copy")
    }
    try action()
    let observed: Int
    do {
        observed = try waitFor("expected fixture clipboard write", timeoutSec: 3) {
            let change = board.changeCount
            return change != originalChange && board.string(forType: .string) == expected ? change : nil
        }
    } catch {
        throw DriverError("Expected fixture clipboard write not observed (clipboard changed: \(board.changeCount != originalChange))")
    }
    // Restore the user's prior content only if the clipboard is still our fixture write.
    if board.changeCount == observed && board.string(forType: .string) == expected {
        board.clearContents()
        if !saved.isEmpty && !board.writeObjects(saved) {
            throw DriverError("Could not restore clipboard after fixture copy")
        }
    }
}

func emit(_ obj: [String: Any]) {
    if let data = try? JSONSerialization.data(withJSONObject: obj),
       let text = String(data: data, encoding: .utf8) {
        print(text)
        fflush(stdout)
    }
}

func waitFor<T>(_ description: String, timeoutSec: Double = 10.0, _ check: () throws -> T?) throws -> T {
    let deadline = clock.now + .milliseconds(Int(timeoutSec * 1000))
    repeat {
        if let value = try check() { return value }
        Thread.sleep(forTimeInterval: 0.03)
    } while clock.now < deadline
    throw DriverError("Timed out waiting for \(description)")
}

func axRead(_ node: AXUIElement, _ attribute: String) -> (AXError, CFTypeRef?) {
    var value: CFTypeRef?
    let status = AXUIElementCopyAttributeValue(node, attribute as CFString, &value)
    return (status, value)
}

func ax<T>(_ node: AXUIElement, _ attribute: String) -> T? {
    let (status, value) = axRead(node, attribute)
    return status == .success ? value as? T : nil
}

func descendants(_ root: AXUIElement) -> [AXUIElement] {
    var nodes = [root]
    var index = 0
    while index < nodes.count && nodes.count < 2_000 {
        let children: [AXUIElement] = ax(nodes[index], kAXChildrenAttribute) ?? []
        nodes.append(contentsOf: children.prefix(2_000 - nodes.count))
        index += 1
    }
    return nodes
}

func axName(_ element: AXUIElement) -> String {
    let title: String = ax(element, kAXTitleAttribute) ?? ""
    if !title.isEmpty { return title }
    let desc: String = ax(element, kAXDescriptionAttribute) ?? ""
    if !desc.isEmpty { return desc }
    return ax(element, kAXIdentifierAttribute) ?? ""
}

func axFrame(_ element: AXUIElement) -> CGRect? {
    guard let posVal: AXValue = ax(element, kAXPositionAttribute),
          let sizeVal: AXValue = ax(element, kAXSizeAttribute) else { return nil }
    var pos = CGPoint.zero
    var size = CGSize.zero
    guard AXValueGetValue(posVal, .cgPoint, &pos),
          AXValueGetValue(sizeVal, .cgSize, &size), size.width > 0, size.height > 0 else { return nil }
    return CGRect(origin: pos, size: size)
}

func frontmost(_ running: NSRunningApplication) -> Bool {
    ax(AXUIElementCreateApplication(running.processIdentifier), kAXFrontmostAttribute) ?? false
}

func activateAndWait(_ running: NSRunningApplication) throws {
    _ = running.activate(options: [.activateAllWindows])
    let _: Bool = try waitFor("sail-client to become frontmost", timeoutSec: 5.0) {
        if running.isTerminated { throw DriverError("sail-client exited while activating") }
        return frontmost(running) ? true : nil
    }
}

func sendKey(
    _ code: Int,
    to running: NSRunningApplication,
    flags: CGEventFlags = [],
    character: UInt16? = nil
) throws {
    if !frontmost(running) {
        try activateAndWait(running)
    }
    for down in [true, false] {
        guard let event = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(code), keyDown: down) else {
            throw DriverError("Could not create keyboard event")
        }
        event.flags = flags
        if var unit = character {
            event.keyboardSetUnicodeString(stringLength: 1, unicodeString: &unit)
        }
        event.postToPid(running.processIdentifier)
    }
}

func typeText(_ text: String, to running: NSRunningApplication) throws {
    try activateAndWait(running)
    for unit in text.utf16 {
        try sendKey(0, to: running, character: unit)
        Thread.sleep(forTimeInterval: 0.008)
    }
}

func captureWindow(_ running: NSRunningApplication, to path: String) throws -> (UInt32, Int, Int) {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    let matches = windows.filter {
        ($0[kCGWindowOwnerPID as String] as? pid_t) == running.processIdentifier &&
        ($0[kCGWindowLayer as String] as? Int) == 0
    }
    guard let first = matches.first,
          let id = first[kCGWindowNumber as String] as? UInt32,
          !running.isTerminated else {
        throw DriverError("Expected on-screen Sail window, found \(matches.count)")
    }
    let url = URL(fileURLWithPath: path)
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    let capture = Process()
    capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    capture.arguments = ["-l", String(id), "-o", "-x", path]
    try capture.run()
    capture.waitUntilExit()
    guard capture.terminationStatus == 0,
          let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
        throw DriverError("screencapture failed for \(path)")
    }
    return (id, image.width, image.height)
}

func stopOwnedProcess(_ process: Process) {
    guard process.isRunning else { return }
    process.terminate()
    let deadline = clock.now + .seconds(2)
    while process.isRunning && clock.now < deadline {
        Thread.sleep(forTimeInterval: 0.02)
    }
    if process.isRunning {
        kill(process.processIdentifier, SIGKILL)
    }
}

func run() throws {
    let args = Array(CommandLine.arguments.dropFirst())
    guard let executablePath = args.first else {
        throw DriverError("Usage: native-chat-driver <sail-client-bin> [args...]")
    }
    let childArgs = Array(args.dropFirst())

    guard AXIsProcessTrusted() else {
        throw DriverError("macOS Accessibility permission is required")
    }
    guard CGPreflightScreenCaptureAccess() else {
        throw DriverError("macOS Screen Recording permission is required")
    }

    let process = Process()
    process.executableURL = URL(fileURLWithPath: executablePath)
    process.arguments = childArgs
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = FileHandle.nullDevice
    process.standardError = FileHandle.nullDevice
    try process.run()
    defer { stopOwnedProcess(process) }

    let pid = process.processIdentifier
    let running: NSRunningApplication = try waitFor("sail-client NSRunningApplication", timeoutSec: 8.0) {
        guard process.isRunning else {
            throw DriverError("sail-client exited early with status \(process.terminationStatus)")
        }
        guard let app = NSRunningApplication(processIdentifier: pid), !app.isTerminated else { return nil }
        return app
    }

    let axApp = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(axApp, 1.0)

    let window: AXUIElement = try waitFor("Sail AX window", timeoutSec: 10.0) {
        guard !running.isTerminated else { throw DriverError("sail-client exited before window appeared") }
        let windows: [AXUIElement] = ax(axApp, kAXWindowsAttribute) ?? []
        return windows.first(where: { axName($0) == windowTitle }) ?? windows.first
    }

    try activateAndWait(running)
    emit(["ready": true, "pid": pid, "windowTitle": axName(window)])

    while let line = readLine() {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { continue }
        guard let data = trimmed.data(using: .utf8),
              let req = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let cmd = req["cmd"] as? String else {
            emit(["ok": false, "error": "Invalid JSON command"])
            continue
        }

        do {
            switch cmd {
            case "capture":
                guard let path = req["path"] as? String else {
                    throw DriverError("capture requires path")
                }
                let (wid, w, h) = try captureWindow(running, to: path)
                emit(["ok": true, "windowId": wid, "width": w, "height": h, "path": path])

            case "resize":
                guard let width = req["width"] as? Double, let height = req["height"] as? Double,
                      width > 0, height > 0 else { throw DriverError("resize requires positive width and height") }
                var size = CGSize(width: width, height: height)
                guard let value = AXValueCreate(.cgSize, &size),
                      AXUIElementSetAttributeValue(window, kAXSizeAttribute as CFString, value) == .success else {
                    throw DriverError("Could not resize owned window")
                }
                let actual = axFrame(window)
                emit(["ok": true, "width": actual?.width ?? 0, "height": actual?.height ?? 0])

            case "type":
                guard let text = req["text"] as? String else {
                    throw DriverError("type requires text")
                }
                try typeText(text, to: running)
                emit(["ok": true])

            case "press_copy":
                guard let expected = req["expectedClipboard"] as? String else {
                    throw DriverError("press_copy requires expectedClipboard")
                }
                try checkClipboardWrite(expected) {
                    try sendKey(kVK_ANSI_C, to: running, flags: .maskCommand)
                }
                emit(["ok": true])

            case "press_enter":
                try sendKey(kVK_Return, to: running)
                emit(["ok": true])

            case "press_undo":
                try sendKey(kVK_ANSI_Z, to: running, flags: .maskCommand)
                emit(["ok": true])

            case "press_redo":
                try sendKey(kVK_ANSI_Z, to: running, flags: [.maskCommand, .maskShift])
                emit(["ok": true])

            case "focus_composer":
                let field: AXUIElement? = try? waitFor("AXTextField composer", timeoutSec: 5.0) {
                    let nodes = descendants(window)
                    return nodes.first(where: {
                        let r: String = ax($0, kAXRoleAttribute) ?? ""
                        return r == (kAXTextFieldRole as String) || r == (kAXTextAreaRole as String)
                    })
                }
                if let field {
                    _ = AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
                    try activateAndWait(running)
                    emit(["ok": true, "name": axName(field)])
                } else {
                    try activateAndWait(running)
                    emit(["ok": true, "name": "default-focused"])
                }

            case "click_ax":
                let targetName = req["name"] as? String ?? ""
                let targetId = req["id"] as? String
                let targetRole = req["role"] as? String
                let exactOnly = req["exact"] as? Bool ?? false
                let timeout = (req["timeoutMs"] as? Double ?? 8000.0) / 1000.0
                let button: AXUIElement = try waitFor("AX element '\(targetId ?? targetName)'", timeoutSec: timeout) {
                    let windowFrame = axFrame(window)
                    let nodes = descendants(window)
                    let matchingRole = nodes.filter { node in
                        let r: String = ax(node, kAXRoleAttribute) ?? ""
                        if let targetRole, r != targetRole { return false }
                        if let frame = axFrame(node), let windowFrame,
                           !windowFrame.contains(CGPoint(x: frame.midX, y: frame.midY)) { return false }
                        return true
                    }
                    if let targetId {
                        if let byId = matchingRole.first(where: { (ax($0, kAXIdentifierAttribute) ?? "") == targetId }) {
                            return byId
                        }
                    }
                    if let exact = matchingRole.first(where: { axName($0) == targetName }) {
                        return exact
                    }
                    if exactOnly {
                        return nil
                    }
                    return matchingRole.first(where: { axName($0).contains(targetName) })
                }
                try activateAndWait(running)
                var clickedPoint: CGPoint?
                try checkClipboardWrite(req["expectClipboard"] as? String) {
                    if let frame = axFrame(button), let windowFrame = axFrame(window) {
                            let center = CGPoint(x: frame.midX, y: frame.midY)
                            guard windowFrame.contains(center) else {
                                throw DriverError("AX element '\(targetName)' is outside the owned window")
                            }
                            clickedPoint = center
                            if let move = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: center, mouseButton: .left) {
                                move.post(tap: .cghidEventTap)
                                Thread.sleep(forTimeInterval: 0.02)
                            }
                            if let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: center, mouseButton: .left),
                               let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: center, mouseButton: .left) {
                                down.setIntegerValueField(.mouseEventClickState, value: 1)
                                up.setIntegerValueField(.mouseEventClickState, value: 1)
                                down.post(tap: .cghidEventTap)
                                Thread.sleep(forTimeInterval: 0.03)
                                up.post(tap: .cghidEventTap)
                            }
                    }
                    if clickedPoint == nil {
                        let status = AXUIElementPerformAction(button, kAXPressAction as CFString)
                        guard status == .success else {
                            throw DriverError("AXPress failed for '\(targetName)' (AX error \(status.rawValue))")
                        }
                    }
                }
                emit([
                    "ok": true,
                    "name": axName(button),
                    "x": clickedPoint?.x ?? -1,
                    "y": clickedPoint?.y ?? -1,
                ])

            case "scroll":
                guard let frame = axFrame(window), let delta = req["delta"] as? Int32,
                      let x = req["x"] as? Double, let y = req["y"] as? Double else {
                    throw DriverError("scroll requires window-relative x, y and pixel delta")
                }
                let point = CGPoint(x: frame.minX + x, y: frame.minY + y)
                guard frame.contains(point) else { throw DriverError("scroll point outside owned window") }
                try activateAndWait(running)
                guard let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0) else {
                    throw DriverError("Could not create scroll event")
                }
                event.location = point
                event.post(tap: .cghidEventTap)
                emit(["ok": true])

            case "drag_pointer":
                guard let frame = axFrame(window), let x = req["x"] as? Double,
                      let y = req["y"] as? Double, let toX = req["toX"] as? Double,
                      let toY = req["toY"] as? Double else {
                    throw DriverError("drag_pointer requires window-relative start and end points")
                }
                let start = CGPoint(x: frame.minX + x, y: frame.minY + y)
                let end = CGPoint(x: frame.minX + toX, y: frame.minY + toY)
                guard frame.contains(start), frame.contains(end) else {
                    throw DriverError("pointer points outside owned window")
                }
                try activateAndWait(running)
                let flags: CGEventFlags = req["shift"] as? Bool == true ? .maskShift : []
                let clickCount = req["clickCount"] as? Int ?? 1
                guard (1...3).contains(clickCount) else { throw DriverError("Invalid click count") }
                func postPointer(_ type: CGEventType, _ at: CGPoint) throws {
                    guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: at, mouseButton: .left) else {
                        throw DriverError("Could not create pointer event")
                    }
                    event.flags = flags
                    event.setIntegerValueField(.mouseEventClickState, value: Int64(clickCount))
                    event.post(tap: .cghidEventTap)
                }
                try postPointer(.mouseMoved, start)
                Thread.sleep(forTimeInterval: 0.04)
                try postPointer(.leftMouseDown, start)
                Thread.sleep(forTimeInterval: 0.08)
                if start != end {
                    for step in 1...8 {
                        let fraction = Double(step) / 8
                        let point = CGPoint(x: start.x + (end.x - start.x) * fraction,
                                            y: start.y + (end.y - start.y) * fraction)
                        try postPointer(.leftMouseDragged, point)
                        Thread.sleep(forTimeInterval: 0.035)
                    }
                }
                try postPointer(.leftMouseUp, end)
                Thread.sleep(forTimeInterval: 0.05)
                emit(["ok": true])

            case "move_mouse":
                guard let frame = axFrame(window), let x = req["x"] as? Double,
                      let y = req["y"] as? Double else { throw DriverError("move_mouse requires window-relative x and y") }
                let point = CGPoint(x: frame.minX + x, y: frame.minY + y)
                guard frame.contains(point) else { throw DriverError("mouse point outside owned window") }
                try activateAndWait(running)
                guard let event = CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: point, mouseButton: .left) else {
                    throw DriverError("Could not create mouse move event")
                }
                event.post(tap: .cghidEventTap)
                emit(["ok": true])

            case "assert_ax_label":
                guard let expected = req["label"] as? String else {
                    throw DriverError("assert_ax_label requires a label")
                }
                _ = try waitFor("fixture accessibility label", timeoutSec: 3) {
                    descendants(window).first(where: { axName($0) == expected })
                }
                emit(["ok": true])

            case "ax_dump":
                let nodes = descendants(window).map { node -> [String: Any] in
                    let role: String = ax(node, kAXRoleAttribute) ?? ""
                    let title: String = ax(node, kAXTitleAttribute) ?? ""
                    let desc: String = ax(node, kAXDescriptionAttribute) ?? ""
                    let id: String = ax(node, kAXIdentifierAttribute) ?? ""
                    let val: String = ax(node, kAXValueAttribute) ?? ""
                    let foc: Bool = ax(node, kAXFocusedAttribute) ?? false
                    return ["role": role, "title": title, "desc": desc, "id": id, "value": val, "focused": foc]
                }
                emit(["ok": true, "nodes": nodes])

            case "quit":
                if let closeBtn: AXUIElement = ax(window, kAXCloseButtonAttribute) {
                    _ = AXUIElementPerformAction(closeBtn, kAXPressAction as CFString)
                } else {
                    stopOwnedProcess(process)
                }
                emit(["ok": true])
                return

            default:
                emit(["ok": false, "error": "Unknown command: \(cmd)"])
            }
        } catch {
            emit(["ok": false, "error": error.localizedDescription])
        }
    }
}

do {
    try run()
} catch {
    emit(["ready": false, "ok": false, "error": error.localizedDescription])
    exit(1)
}
