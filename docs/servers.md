# Servers for an agent

You can give one agent a few servers by name, with the login. The agent reaches a server by that name and is not shown the password.

The list gives an agent access. It does not limit where the agent can connect. Read [What this does not protect](#what-this-does-not-protect) before you add a server that matters.

## Add a server

Open the agent, choose **Servers** in the panel beside the terminal, and press **Add server**. The servers belong to this agent only. An agent can have 20.

| Field | What to fill in |
|---|---|
| Name | What the agent calls it. 1 to 40 letters, digits, `-`, `_` or `.`, beginning with a letter or digit. |
| Protocol | SSH or RDP. |
| Address | A host name or an IP address. For SSH also a `Host` of your SSH configuration. No `user@` and no `:port`. |
| Port | Empty means 22, or what your SSH configuration says. For RDP it means 3389. |
| User name | For SSH, empty means what your SSH configuration says, else your own. For RDP it may be `DOMAIN\name`. Set it for RDP if Switchyard should log in. |
| Sign in with | See below. |

**Save and try** saves and then tries the connection. The agent must be running for that; otherwise the button is **Save**.

A new server is not ready yet. First you [accept its key or certificate](#the-servers-key-or-certificate).

A change applies at once. The agent needs no restart. When you remove a server, or change its address, port, user name or login, open connections to it end within about 20 seconds. Changing the address or the port also forgets the accepted key.

## Protocols

**SSH** is for Linux, and for Windows through its own OpenSSH server. The agent runs commands there. To add the server to Windows, in PowerShell as administrator:

```powershell
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Start-Service sshd
Set-Service sshd -StartupType Automatic
```

Check that the Windows firewall lets port 22 in.

**RDP** is a desktop. You open it from the app. The agent can only check whether the server answers and whether the login works. If an agent should work on a Windows machine, add it as an SSH server. To also look at it yourself, add it a second time as an RDP server under another name.

There is no WinRM.

## Ways to sign in

- **Password.** It is kept in KWallet, your keyring or the Keychain. It can never be read back. You can **Replace** or **Forget** it.
- **Key file** (SSH only). The path of a private key on the computer where the agent runs. For an agent on a host, that is a file on the host. Switchyard never copies it. Nobody but you may be able to read it (`chmod 600`). The path may not contain `%` or `${`. If the key has a passphrase that your ssh-agent does not hold, type it into **Passphrase**.
- **My own SSH setup** (SSH). The agent's computer logs in as `ssh ADDRESS` does in a terminal there, with your configuration and ssh-agent. Nothing is asked.
- **The RDP program asks** (RDP). You type the password into the RDP program when you open the desktop.

Your SSH configuration applies for all of them (`HostName`, `Port`, `User`, `ProxyJump` and so on). Switchyard overrides what would weaken the check of the server's key, forward something, share a connection or run a command of its own.

## The server's key or certificate

Nothing is sent to a server until you have accepted its key (SSH) or certificate (RDP). The first try ends with **Check the server's key** and a fingerprint. Compare it with the one on the server, then press **Accept key** or **Accept certificate**. Then press **Try**.

On a Linux server, for SSH (use the file of the key type that the app shows):

```sh
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

On a Windows SSH server:

```powershell
ssh-keygen -lf C:\ProgramData\ssh\ssh_host_ed25519_key.pub
```

For xrdp (the app shows the same digits in small letters):

```sh
openssl x509 -in /etc/xrdp/cert.pem -noout -fingerprint -sha256
```

Your own `known_hosts` does not count. You accept each server once for each agent.

### When it has changed

You read **The server's key has changed. Nothing is sent to it until you accept the new key.** The panel shows the old and the new fingerprint.

A server that was set up again has a new key. A Windows server also makes itself a new RDP certificate from time to time. Another machine that answers in the server's place looks the same. So compare the new fingerprint on the server itself, by a way you trust. Press **Accept the new key** (or **certificate**) only if it matches. If it does not, leave it and find out why.

## Try

**Try** connects the way the agent would, from the computer where it runs, and runs nothing. It takes up to 45 seconds. The row then says **Ready** with the time, or what is wrong. For RDP it can also say **It answers. The password was not tried.**

Try needs a running agent. It also ends the hold after a [refused login](#after-a-refused-login).

## Open an RDP desktop

**Open** starts an RDP program on your computer, also for an agent on a host. So your computer must reach the server itself. The agent must be running.

Only FreeRDP is given the password. It gets it from Switchyard and accepts only the certificate you accepted.

| Your system | Install FreeRDP with |
|---|---|
| Linux | `sudo apt install freerdp3-x11`, or your system's FreeRDP package |
| macOS | `brew install freerdp` |

FreeRDP 2 and 3 work; take 3. Switchyard looks for it only in `/usr/bin`, `/usr/local/bin` and `/run/current-system/sw/bin` on Linux, and in `/opt/homebrew/bin`, `/usr/local/bin` and `/usr/bin` on macOS. It must be a file that only you or root can change. A copy elsewhere on your `PATH` is not used.

Without FreeRDP, or when there is nothing to log in with (no user name, no saved password, or **The RDP program asks**), Switchyard starts your desktop's program where there is one: KRDC on KDE, Connections or Remmina on GNOME, Windows App or Microsoft Remote Desktop on macOS. That program asks for the password itself, and asks about the certificate by its own rules.

## What the agent can do

Every agent is told about these commands, also before you give it a server.

```sh
yard servers                      # name, protocol, address and state
yard connect NAME -- COMMAND      # one command; its output and exit code
yard connect NAME < script.sh     # several commands
```

- There is no terminal. A command that asks something, such as a `sudo` password, does not work. The agent is told to use commands that ask nothing (`sudo -n`).
- A command without a terminal is stopped after 10 minutes. `--timeout SECONDS` changes that (0 means never, at most a day).
- Stopping `yard connect` does not stop the command on the server: after the time limit, Ctrl-C or a kill it may still run there, as with plain `ssh`. To limit it on the server, run it as `timeout 60 COMMAND` (Linux).
- Windows: 5 MB of input into PowerShell hangs, with plain `ssh` too. The Windows shell loses characters outside ASCII.
- Exit code 255 means that the command did not run or the connection broke. A line that begins with `yard connect:` says why.
- There is no copy command. Files go through input and output: `yard connect NAME -- 'cat > /tmp/f' < f`.
- For RDP, `yard connect NAME` says whether the server answers and, where it can try, whether the login works. The login is tried when the way to sign in is Password, a user name and password are set, the server has Network Level Authentication, and FreeRDP is installed where the agent runs. FreeRDP 2 also needs a display there.
- A server that lets the user in without asking for the password is not marked **Ready**. You read **It let this user in without asking for the password.**

`yard` has no command to add or change a server or to accept a key, and the agent is told of none. That is [not a barrier](#what-this-does-not-protect). When a server needs you, the agent is told to wait, and you get a notice.

## Agents on other computers

The agent's `ssh` runs on the host, with the host's network, SSH configuration and key files. Install FreeRDP on the host if the agent should check RDP logins.

The password is stored only on your computer. At each login it travels to the host and is in the host's memory for that moment. It is not stored there. Whoever has root on the host could catch it.

The host needs a Switchyard that knows servers. Until then the panel says **Update Switchyard on NAME to use servers.** and shows the command.

## When passwords are deleted

A saved password or passphrase is deleted when you:

- remove the server, press **Forget**, or change the way to sign in;
- finish or discard the agent. The list stays, without buttons;
- remove the agent, or forget its host together with its agents.

An agent whose pull request is in review keeps its passwords until it is done or removed. An agent that you take up again after it was done keeps the list, and you type its passwords again. An agent that failed, was retried or continued keeps its servers and passwords. If the key store does not answer, the deletion is done at the next start of Switchyard.

On KDE a deleted password leaves an empty entry in KWallet. It holds nothing.

## After a refused login

When a server refuses a login, Switchyard tries nothing again. It gives the password to nobody, the agent's `yard connect` stops at once, and you get one notice. So an agent cannot lock the account by trying again and again.

Check the user name and password on the server. Then press **Try**, or edit the login and save.

The password is also held back after three logins in a row that got it and never finished (**Three logins in a row did not finish.**). **Try** or a new password ends that too.

## Limits

- An agent that may use a server can do there everything that the user on the server can do, and can go on from there.
- The agent's computer needs OpenSSH 8.5 or newer. Debian 11 and older have 8.4.
- A jump host needs a key that asks nothing: no passphrase, or one that your ssh-agent holds. Its own key must already be in your `known_hosts`. Switchyard gives a jump host no password and no passphrase.
- A second factor or another extra question is not answered.
- If `ssh` on the agent's computer is a wrapper script, it must end with `exec` of the real `ssh`. Otherwise password and passphrase logins fail, and the agent reads that a jump host asks for a password.
- An RDP server that speaks only TLS 1.3 cannot be read. Switch TLS 1.2 on there. An RDP server with only the old RDP security has no certificate and cannot be used.
- There are no port forwards, `scp` or `sftp`, RDP gateways or smart cards.

## What this does not protect

The agent is not shown the password, and it is in no chat, log, command line or file. This is not a lock. The agent is a program that runs as you:

- on the computer where Switchyard runs, it can ask Switchyard directly, as the app does: add or change servers, accept a key, end the hold after a refused login, and get a password;
- from a host it cannot add a server or accept a key, but it can ask the way the login helper does and get the password of its servers;
- it can read your key store with your system's own tools;
- it can run plain `ssh` to any machine that your own keys open, listed or not;
- the rule that only you open a desktop is a rule for the agent, not a barrier.

## When something does not work

| You read | What to do |
|---|---|
| Check the server's key. / Check the server's certificate. | [Compare and accept it](#the-servers-key-or-certificate). |
| The server's key has changed. Nothing is sent to it until you accept the new key. | [Check why](#when-it-has-changed). |
| The server shows another key now. | It changed again while you looked. Compare again. |
| The server refused the password. | Fix the password or user name, then **Try**. |
| The server refused the key, or the passphrase is wrong. | Check that the server has the public key for this user, and the passphrase. |
| The server refused your own SSH login. … | Make `ssh ADDRESS` work in a terminal on the computer it names, then **Try**. |
| The server refused the login. | Check the login, then **Try**. |
| The key needs a passphrase. | Type it into **Passphrase**, or add the key to your ssh-agent. |
| Three logins in a row did not finish. | See whether the server or network drops logins, then **Try**. |
| Could not reach ADDRESS: nothing answers on port N. (or on its SSH port.) | Start the SSH or RDP service, check the port and the firewall. |
| Could not reach ADDRESS: no answer in 10 seconds. | Check that the computer where the agent runs can reach it (VPN, firewall). |
| Could not reach ADDRESS: the name was not found. | Check the address. |
| There is no file PATH on COMPUTER. | Fix the path. It is a path on that computer. |
| Others can read PATH. Run `chmod 600 PATH`. | Run that command there. |
| There is no `ssh` program on COMPUTER. / The `ssh` on COMPUTER is too old: OpenSSH 8.5 or newer is needed. | Install or update OpenSSH there. |
| The password could not be read from KWallet. (or your key store) | Unlock the key store, then **Try**. |
| No password is saved for this server. | Edit the server and type it. |
| KWallet did not take the password, so nothing was saved. … | Unlock the key store and save again. |
| Switchyard did not give the password in this connection, so the login failed. | **Try** again. |
| The connection failed. | Ask the agent to run `yard connect NAME` and tell you what it prints. |
| It let this user in without asking for the password. | The server did not ask, so the saved password was never checked. See how the server lets this user in. |
| It answers. The password was not tried. | No fault. The RDP check could not try the login; see [What the agent can do](#what-the-agent-can-do). |
| Start the agent to try the connection. / Start the agent to open the desktop. | Start the agent. |
| COMPUTER is not connected. | Connect the host. |
| Update Switchyard on COMPUTER to use servers. | Update the host. |
| This agent is finished. Its passwords are deleted. | Nothing can be used for it any more. |
| This agent already has a server named NAME. | Take another name. Capitals do not count. |
| Put the user name and the port into their own fields. | Do so. |

When **Open** or the agent's check fails:

| The line says | What to do |
|---|---|
| No RDP program was found. Install FreeRDP … | [Install it](#open-an-rdp-desktop). |
| The certificate of NAME is not accepted yet. / has changed. | Check it in the panel. |
| xfreerdp cannot ask for a password without a terminal. … | Set **Sign in with** to Password, with a user name. |
| The password could not be read: … | The rest of the line says why. |
| Port N of ADDRESS does not speak RDP. | Check the port. |
| The server offers only the old RDP security, which has no certificate. Switch on TLS there. | Switch TLS on at the server. |
| The server speaks only TLS 1.3. … | Switch TLS 1.2 on at the server. |
| FreeRDP ended with code N. / FreeRDP could not log in (code N). | Try the same server with FreeRDP by hand. |

A jump host that asks for a password shows **The connection failed.** in the app. The agent reads: `yard connect: NAME: the jump host asks for a password; only keys work on a jump host.`

## Before you go back to an older version

Remove the servers from your agents first. An older Switchyard ignores them, so their passwords stay in the key store until a newer one starts again and clears them.
