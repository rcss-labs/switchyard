# Yumdrake

With Yumdrake connected, your own failed runs are in the Inbox, and agents can ask Yumdrake what happened in a deploy and act on it as far as their token allows.

You make up to two tokens, both in Yumdrake's web application, and give them to **Settings, Sources, Yumdrake**.

| Field on the card | Whose token | Used by |
|---|---|---|
| Your token | yours | Switchyard, for the Inbox. No agent gets it. |
| Agents' token (optional) | a Yumdrake `service` user's | agents, as `YUMDRAKE_TOKEN`, with `YUMDRAKE_SERVER` |

They are two so that runs agents start do not count as yours: those would show in your Inbox, and Yumdrake may not let you approve a run you started. Each field works without the other.

**Server** is the address you open Yumdrake at, such as `https://yumdrake.example.com`. It must be `https`; plain `http` is accepted only for `localhost`.

## Your token

1. Open `<server>/cli` in the browser and find **Create token**.
2. **Token name**: for example `switchyard-inbox`.
3. **Expires after**: 90 days unless you choose otherwise, 365 at most. When it expires, Switchyard says the token is refused and you make a new one.
4. Choose **Limited** and switch on **Read only**.
5. Under **Permissions** tick **View logs**, for the environments whose logs an AI may read (see below). It is offered only when you have it yourself.
6. **Create token**, copy it (it is shown once) and paste it into **Your token**.

Without **View logs** the Inbox still lists your failed runs. The card says the token is missing it, and an agent you start on a run gets no log lines.

## The agents' token

This takes a global admin in Yumdrake. A service user is an account for machines: it cannot sign in, and an admin makes its tokens for it.

1. **Admin, Users, Add a user**: a name such as `Switchyard agents`, an email, and **Sign-in kind** `Service`. The form asks for a password even so; put in a long random one and forget it.
2. **Admin, Groups and permissions**: make a group with what agents may do, then add the user to it with **Edit groups** on the user's row. To begin with, give **View logs** only. Every signed-in user can already see jobs, runs and versions.
3. **Admin, CLI tokens, Create a service account token**: choose the account under **Service account**, then name, lifetime, **Limited**, **Read only** and **View logs** as for your own token.
4. **Create token**, copy it and paste it into **Agents' token**.

A token can do only what both its user and its own permissions allow. To let agents start or cancel runs later, give the group `run` or `cancel` for the environments you mean, tick the same on the token and switch **Read only** off. Yumdrake's permissions, approvals and freezes are what limit an agent; Switchyard limits nothing.

If you cannot have a service user, leave the field empty, or give a second token of your own. Then what agents start counts as yours.

## Installing the CLI

Agents use Yumdrake's own command, `yumdrake`. Switchyard does not install or update it. Install it on every computer where agents run, including remote hosts:

```sh
curl -fsSL https://raw.githubusercontent.com/rcss-labs/yumdrake/main/cli/install.sh | bash
yumdrake version
```

The script checks the download against the release's checksums and installs into `/usr/local/bin`, or into `~/.local/bin` when it cannot write there. Archives to install by hand are on the [releases page](https://github.com/rcss-labs/yumdrake/releases), under tags that start with `cli-v`.

You do not need `yumdrake login` for agents: they get the server and their token from Switchyard, and those win over a sign-in of your own on that computer. An agent on a remote host gets neither when the server is on `localhost`, which is another computer there.

## Give View logs only where an AI may read the logs

Yumdrake has a data policy for each environment label that says what an AI assistant may see. Switchyard keeps to it for what it sends an agent itself: the brief of a failed run is Yumdrake's own handoff text, which applies that policy.

The CLI does not. An agent that runs `yumdrake runs log` gets the stored log as it is, and is held only by the token's permissions. So tick **View logs** for an environment only if an AI may read everything its deploys print. **View logs** can be limited by label, environment or folder, on the group and on the token, for both tokens.

## Taking a token away

Revoke it on `<server>/cli`, or for a service user's token under **Admin, CLI tokens**. **Disconnect** on the card makes Switchyard forget it but leaves it valid in Yumdrake. An agent that is already running keeps what it was started with until it is revoked.
