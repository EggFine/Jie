// The one part of Jie that is not Rust: macOS only lets Swift use its own translator.
// A small library beside the program, opened by the process that translates and by no other.
import Foundation
import Translation

public typealias Tell = @convention(c) (UnsafeMutableRawPointer, Int32, UnsafePointer<CChar>) -> Void

private struct Told: @unchecked Sendable {
    let to: UnsafeMutableRawPointer
    let tell: Tell
}

private final class End: @unchecked Sendable {
    var code: Int32 = 4
}

/// 0 both languages are here, 1 they can be fetched in the system settings, 2 not at all.
private func state(_ from: Locale.Language, _ to: Locale.Language) async -> Int32 {
    switch await LanguageAvailability().status(from: from, to: to) {
    case .installed: return 0
    case .supported: return 1
    default: return 2
    }
}

/// `texts` is a JSON list. Each translation is told as it comes, with its number.
/// 0 is well, 1 and 2 as above, 4 something else.
@_cdecl("jie_words")
public func words(_ from: UnsafePointer<CChar>, _ to: UnsafePointer<CChar>, _ texts: UnsafePointer<CChar>, _ whom: UnsafeMutableRawPointer, _ tell: @escaping Tell) -> Int32 {
    let (a, b) = (Locale.Language(identifier: String(cString: from)), Locale.Language(identifier: String(cString: to)))
    guard let all = try? JSONDecoder().decode([String].self, from: Data(String(cString: texts).utf8)) else { return 4 }
    let (told, end, done) = (Told(to: whom, tell: tell), End(), DispatchSemaphore(value: 0))
    let trace = ProcessInfo.processInfo.environment["JIE_TRACE"] != nil
    Task.detached {
        defer { done.signal() }
        end.code = await state(a, b)
        if trace { "macOS says \(end.code) to \(a.minimalIdentifier) into \(b.minimalIdentifier)".withCString { told.tell(told.to, -1, $0) } }
        if end.code != 0 { return }
        let session = TranslationSession(installedSource: a, target: b)
        let requests = all.enumerated().map { TranslationSession.Request(sourceText: $1, clientIdentifier: String($0)) }
        do {
            for try await r in session.translate(batch: requests) {
                if let n = r.clientIdentifier.flatMap({ Int32($0) }) {
                    r.targetText.withCString { told.tell(told.to, n, $0) }
                }
            }
        } catch {
            end.code = 4
            "\(error)".withCString { told.tell(told.to, -1, $0) }
        }
    }
    // Its answers come by way of the main thread, which must not sleep meanwhile.
    while done.wait(timeout: .now() + (Thread.isMainThread ? 0 : 1)) == .timedOut {
        if Thread.isMainThread { RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.02)) }
    }
    return end.code
}
