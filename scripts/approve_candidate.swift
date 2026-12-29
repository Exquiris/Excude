import Foundation
import LocalAuthentication

guard CommandLine.arguments.count >= 2, let reason = CommandLine.arguments.last else {
    exit(2)
}
let context = LAContext()
context.touchIDAuthenticationAllowableReuseDuration = 0
var error: NSError?
guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
    fputs("macOS device owner authentication is unavailable.\n", stderr)
    exit(3)
}
context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { approved, _ in
    exit(approved ? 0 : 4)
}
RunLoop.main.run()
