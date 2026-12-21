// The floor for launch-*, SwiftUI's: a WindowGroup with one Text (control.m says how it is used).
import SwiftUI
@main struct Control: App {
    var body: some Scene { WindowGroup { Text("Hello").frame(width: 1280, height: 800) } }
}
