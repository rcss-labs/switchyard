# Yumdrake

With Yumdrake connected, your own failed runs are in the Inbox, or those of everybody if you choose so, and agents can ask Yumdrake what happened in a deploy and act on it as far as their token allows.

You make up to two tokens, both in Yumdrake's web application, and give them to **Settings, Sources, Yumdrake**.

| Field on the card | What the card says | Used by |
|---|---|---|
| Your token | "Your own read-only token. Allow view_logs, so that an agent you start on a run gets its log." | Switchyard, for the Inbox. No agent gets it. |
| Agents' token (optional) | "A token of a service user. A global admin of Yumdrake creates it. Start with read-only." | agents, as `YUMDRAKE_TOKEN`, with `YUMDRAKE_SERVER` |

They are two so that runs agents start do not count as yours: those would show in your Inbox, and Yumdrake may not let you approve a run you started. Each field works without the other.

**Server** is the address you open Yumdrake at, such as `https://yumdrake.example.com`. It must be `https`; plain `http` is accepted only for `localhost` or a loopback address such as `127.0.0.1`.

## Your token

1. Open `<server>/cli` in the browser and find **Create token**.
2. **Token name**: for example `switchyard-inbox`.
3. **Expires after**: 90 days unless you choose otherwise, 365 at most. When it expires, Switchyard says the token is refused and you make a new one.
4. Choose **Limited** and switch on **Read only**.
5. Under **Permissions** tick **View logs**. The box cannot be narrowed further than Yumdrake offers it: if you are not an admin it shows your own grants, one box for each label, environment or folder you hold it for, so tick those whose logs an AI may read. **An admin is offered one box, for every environment, and cannot narrow their own token.**
6. **Create token**, copy it (it is shown once) and paste it into **Your token**.

Without **View logs** the Inbox still lists your failed runs. The card says the token is missing it, and an agent you start on a run gets no log lines.

## The agents' token

This takes a global admin in Yumdrake. A service user is an account for machines: it cannot sign in, and an admin makes its tokens for it.

1. **Admin, Users, Add a user**: a name such as `Switchyard agents`, an email, and **Sign-in kind** `Service`. The form asks for a password even so; put in a long random one and forget it.
2. **Admin, Groups and permissions**: make a group with what agents may do, then add the user to it with **Edit groups** on the user's row. To begin with, give **View logs** only. **This is where you choose the environments**: give each grant the label, environment or folder you mean, one grant for each. A grant on a folder covers the jobs in it and in its subfolders. The token cannot narrow them afterwards. Every signed-in user can already see jobs, runs and versions.
3. **Admin, CLI tokens, Create a service account token**: choose the account under **Service account**, then name, lifetime, **Limited**, **Read only** and **View logs**. The box here stands for every environment; the user's group is what limits it.
4. **Create token**, copy it and paste it into **Agents' token**.

A token can do only what both its user and its own permissions allow.

### Letting agents change things

To let agents start or cancel runs, give the group `run` or `cancel` for the environments you mean, tick the same on the token and switch **Read only** off. Know what that does:

- An agent with such a token **can start and cancel deploys in those environments without asking you**. Switchyard tells agents to do so only when you ask, but that is guidance to the agent, not a check. Text an agent reads, such as a line in a log, can steer it.
- Start with `dev`.
- **Never grant `approve`.**
- A run the service user started may be approved by the very person who made its token: Yumdrake compares accounts, not people.

Yumdrake's permissions, approvals and freezes are what limit an agent; Switchyard limits nothing.

If you cannot have a service user, leave the field empty, or give a second token of your own, made with **Read only** on. An agent with a token of yours that may change things starts runs as you, and they count as yours.

## Installing the CLI

Agents use Yumdrake's own command, `yumdrake`. Switchyard does not install or update it. Install it on every computer where agents run, including remote hosts:

Take a release's archive and check it against the release's checksums. This is for `cli-v0.1.0` on Linux x86_64; for another computer set `os` to `darwin` or `arch` to `arm64`, and for a newer release change `v` (see the [releases page](https://github.com/rcss-labs/yumdrake/releases), under tags that start with `cli-v`):

```sh
v=cli-v0.1.0 os=linux arch=amd64
name=yumdrake_${os}_${arch}
url=https://github.com/rcss-labs/yumdrake/releases/download/$v
curl -fsSLO "$url/$name.tar.gz"
curl -fsSLO "$url/checksums.txt"
grep " $name.tar.gz\$" checksums.txt | sha256sum -c   # on macOS: shasum -a 256 -c
```

Only when that prints `OK`, install it into a folder on your `PATH`:

```sh
tar -xzf "$name.tar.gz"
mkdir -p ~/.local/bin && mv "$name/yumdrake" ~/.local/bin/
yumdrake version
```

You do not need `yumdrake login` for agents: they get the server and their token from Switchyard, and those win over a sign-in of your own on that computer. An agent on a remote host gets neither when the server is on `localhost`, which is another computer there.

## Give View logs only where an AI may read the logs

The card's help says: "Agents can read every log their token allows. Give view_logs only for environments whose logs an AI may read."

Yumdrake has a data policy for each environment label that says what an AI assistant may see. Switchyard keeps to it for what it sends an agent itself: the brief of a failed run is Yumdrake's own handoff text, which applies that policy.

The CLI does not. What an agent reads with it is held only by the token's permissions:

- `yumdrake runs log` needs **View logs** and gives the stored log as it is.
- `yumdrake runs show` gives the details of each failure to **any** token, without **View logs** and without the data policy. It does not print the plan of a run, but the plan is a separate read of Yumdrake's API that needs no **View logs** either.

So give **View logs** for an environment only if an AI may read everything its deploys print. You set that on the grant of the group (and, for a token of your own when you are not an admin, by which boxes you tick).

## Taking a token away

Revoke it on `<server>/cli`, or for a service user's token under **Admin, CLI tokens**. **Disconnect** on the card makes Switchyard forget it but leaves it valid in Yumdrake. An agent that is already running keeps what it was started with until it is revoked.
