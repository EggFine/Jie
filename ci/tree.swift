// What others on a Mac are told of Jie's windows; "press NAME" and "set NAME VALUE" act on them.
import Cocoa
let args = CommandLine.arguments
let app = AXUIElementCreateApplication(Int32(args[1])!)
func get(_ e: AXUIElement, _ k: String) -> AnyObject? { var v: AnyObject?; return AXUIElementCopyAttributeValue(e, k as CFString, &v) == .success ? v : nil }
func say(_ e: AXUIElement, _ n: Int) {
    var p = CGPoint.zero, s = CGSize.zero
    if let v = get(e, "AXPosition") { AXValueGetValue(v as! AXValue, .cgPoint, &p) }
    if let v = get(e, "AXSize") { AXValueGetValue(v as! AXValue, .cgSize, &s) }
    let words = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXValue", "AXHelp", "AXFocused", "AXEnabled"].compactMap { k in get(e, k).map { "\(k.dropFirst(2))=\($0)" } }
    print(String(repeating: "  ", count: n) + words.joined(separator: " "), Int(p.x), Int(p.y), Int(s.width), Int(s.height))
}
func all(_ e: AXUIElement) -> [AXUIElement] { (get(e, "AXChildren") as? [AXUIElement]) ?? [] }
func named(_ name: String) -> AXUIElement? {
    for w in all(app) { for e in all(w) where (get(e, "AXDescription") as? String) == name { return e } }
    return nil
}
print("trusted", AXIsProcessTrusted())
switch args.count > 2 ? args[2] : "tree" {
case "press": if let e = named(args[3]) { print("press", AXUIElementPerformAction(e, "AXPress" as CFString).rawValue) } else { print("no", args[3]) }
case "more": if let e = named(args[3]) { print("more", AXUIElementPerformAction(e, "AXIncrement" as CFString).rawValue) } else { print("no", args[3]) }
case "focus":
    if let e = get(app, "AXFocusedUIElement") { say(e as! AXUIElement, 0) } else { print("nothing has the keys") }
default: for w in all(app) { say(w, 0); for e in all(w) { say(e, 1) } }
}
