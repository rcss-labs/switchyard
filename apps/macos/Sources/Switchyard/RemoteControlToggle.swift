import SwiftUI
import SwitchyardKit

/// Remote control of one agent from the owner's phone or browser. Its starting position is the setting of Core, which the owner can
/// change in Settings. Not shown at all for a Core that does not know the setting; for Codex it is off and cannot be switched on.
struct RemoteControlToggle: View {
    @Environment(AppStore.self) private var store
    let agent: AgentKind
    /// nil until the owner touches it: then the setting of Core counts.
    @Binding var choice: Bool?

    var body: some View {
        let setting = store.settings.remoteControl
        if RemoteControlChoice.isShown(setting: setting) {
            let available = store.agentKinds.offersRemoteControl(agent)
            Toggle(isOn: Binding(get: { RemoteControlChoice.isOn(agent: agent, setting: setting, choice: choice) }, set: { choice = $0 })) {
                Text("Remote control")
                Text(available ? "Follow and steer this agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation."
                               : "\(store.agentKinds.name(of: agent)) cannot do this for a single agent yet.")
            }
            .disabled(!available)
        }
    }
}
