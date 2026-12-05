// swift-tools-version: 6.0
// Temino Remote's engine, with no UI: Noise end to end, the relay
// socket, the host protocol and the state the app draws. The app in
// ../App is its views. Test with `swift test` (the interop tests need Node).
import PackageDescription

let package = Package(
    name: "TeminoRemoteKit",
    platforms: [.iOS(.v18), .macOS(.v14)],
    products: [.library(name: "TeminoRemoteKit", targets: ["TeminoRemoteKit"])],
    targets: [
        .target(name: "TeminoRemoteKit"),
        .testTarget(name: "TeminoRemoteKitTests", dependencies: ["TeminoRemoteKit"]),
    ]
)
