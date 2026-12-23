import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct CredentialTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private func form(_ kind: CredentialKind, name: String = "db", reference: String = "item", envVar: String? = "DB_TOKEN", secret: String = "") -> CredentialForm {
        var f = CredentialForm()
        f.binding.name = name; f.binding.kind = kind; f.binding.reference = reference; f.binding.envVar = envVar
        f.secret = secret
        return f
    }

    @Test func theFormOffersFourStores() {
        #expect(CredentialForm.offeredKinds.map(\.label) == ["Keychain", "AWS Secrets Manager", "1Password", "AWS role"])
        #expect(CredentialKind.awsSecretsManager.rawValue == "aws_secrets_manager")
    }

    @Test func theVariableIsRequiredExceptForAnAwsRoleAndGit() {
        #expect(!form(.keychain, envVar: nil).canSave)
        #expect(!form(.onePassword, envVar: "  ").canSave)
        #expect(form(.keychain, name: "git:github.com", envVar: nil).canSave)
        #expect(form(.awsRole, reference: "arn:aws:iam::111111111111:role/r", envVar: nil).canSave)
        #expect(!form(.awsRole, reference: "", envVar: nil).canSave)
        #expect(!form(.keychain, name: "").canSave)
    }

    @Test func onlyTheFieldsOfTheStoreAreSent() {
        var role = form(.awsRole, envVar: "LEFT_OVER", secret: "left over")
        role.binding.awsSourceProfile = "admin"; role.binding.awsRegion = "eu-west-1"
        #expect(role.toSave.envVar == nil && role.secretToSend == nil)
        #expect(role.toSave.awsSourceProfile == "admin" && role.toSave.awsRegion == "eu-west-1")
        var item = form(.keychain, reference: "", secret: "s3cret")
        item.binding.awsRegion = "eu-west-1"
        #expect(item.toSave.reference == "db" && item.toSave.awsRegion == nil && item.secretToSend == "s3cret")
        #expect(form(.awsSecretsManager, secret: "").secretToSend == nil)
        #expect(form(.onePassword, secret: "typed before the store was changed").secretToSend == nil)
    }

    /// A key has lines: only the breaks that came along at the ends are cut.
    @Test func lineBreaksAtTheEndsOfAValueAreCutAndNothingInside() {
        let key = "-----BEGIN KEY-----\n  abc \n-----END KEY-----"
        #expect(form(.keychain, secret: "\r\n\n" + key + "\n\r\n").secretToSend == key)
        #expect(form(.keychain, secret: " spaced ").secretToSend == " spaced ")
        #expect(form(.keychain, secret: "\n\n").secretToSend == nil)
    }

    @Test func theSecretIsSentOnceAndKeptNowhere() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await store.saveCredential(form(.keychain, secret: "s3cret")) == nil)
        #expect(server.state.savedSecrets == ["s3cret"])
        #expect(store.credentials.contains { $0.name == "db" })
        #expect(store.toast?.message == "Agents get it when they are started or resumed.")
        #expect(await store.saveCredential(form(.keychain, name: "other")) == nil)
        #expect(server.state.savedSecrets == ["s3cret", nil])
    }

    @Test func aRefusedSaveIsSaidInTheForm() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.credentialFailure = "the keychain is locked"
        let message = await store.saveCredential(form(.keychain))
        #expect(message?.contains("the keychain is locked") == true)
        #expect(!store.credentials.contains { $0.name == "db" })
    }

    @Test func deletingSaysWhereTheValueStays() {
        #expect(form(.keychain).binding.deleteMessage == "Agents no longer get it. The value stays in Keychain.")
        #expect(form(.awsSecretsManager).binding.deleteMessage == "Agents no longer get it. The value stays in AWS Secrets Manager.")
    }
}
