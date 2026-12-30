# Desktop launcher

`nabs-launcher` opens Not Another Business System like any other program: it remembers the server
of the company and opens it in the browser with one click. The application itself keeps running in
the browser. To connect, the launcher needs no Docker and no administrator rights, stores no passwords
and sends no usage data.

On the first start it offers three choices: install a new server, connect to an existing
server, or try the [demo](https://demo.notbs.org). It speaks English and German.

## Install a server

The server runs on Linux on an Intel or AMD processor (x86-64) with Docker Engine 24, Compose 2.22, Git and curl; 8 GB of
memory and 20 GB of free disk space are recommended. The wizard

1. checks the computer and says what to do when something is missing. It installs and changes
   nothing on the system itself and never asks for the administrator password;
2. asks who will use the server: only this computer (the default) or also other computers in the
   network. Name, port and folder (`~/nabs`) are under the advanced settings and cannot be changed
   later without a new installation;
3. installs the newest release and checks that it answers. If this is interrupted, start the
   launcher again and choose **Continue the installation**.

Afterwards the launcher shows how to sign in for the first time and the security code
for other computers.

**Manage the server** starts, stops, backs up and updates it. Everything there is done by
[`nabsctl`](operations.md), which you can use at any time on the same folder, for instance to
restore a backup. The launcher downloads it from this repository's releases, checks its SHA-256
and afterwards uses the one that updates keep in `.nabs/stack/bin`. An installation made with
`nabsctl` alone can be managed too: choose **Install a new server**, which finds it.

Closing the launcher does not stop an operation that is running, and only one can run at a time.

### Why not on Windows

Windows runs the launcher as a client; its wizard says that the server needs a Linux computer.
Docker Desktop with WSL 2 can run the Linux images, but the installation around them does not carry
over yet. Read from the code, not tried on a Windows computer:

- **Program and Docker access:** `nabsctl` uses Unix file rights, process groups and
  the socket `/var/run/docker.sock`. It does not build for Windows; it would have to run inside a WSL distribution.
- **Files:** secrets and keys are protected by Unix owners and modes, which some containers read under
  their own user. Folders on the Windows drive (`/mnt/c`) do not keep them, so everything, backups included, would have to live
  inside the distribution's virtual disk.
- **Startup:** Docker Desktop starts when someone signs in and WSL stops when idle. After a restart
  or a sign-out the company would have no server.
- **Network:** access from other computers, the Windows firewall and the announcement by multicast DNS depend on
  WSL's network mode (NAT or mirrored).
- **Certificates and licence:** the local authority would have to be handed from WSL to Windows, and Docker
  Desktop needs a paid subscription in larger companies.

A virtual machine with Linux, or a small Linux computer in the network, is the supported way.
macOS builds of the launcher do not exist yet; nothing in its client part depends on Linux or Windows
except the shortcut and the browser certificates.

## Connect

Enter the address you would open in the browser. The launcher checks that Not Another Business
System answers there under a certificate for exactly this address.

A server installed by `nabsctl` has a certificate from its own local authority
(`.nabs/stack/tls/ca.pem`), which no computer knows at first. The launcher then shows a **security code**,
the start of that certificate's SHA-256 fingerprint, and connects only after you confirmed that it
matches the code on the server. There the launcher shows it under **Manage the server**; without
the launcher you can read it with

```sh
openssl x509 -in .nabs/stack/tls/ca.pem -outform DER | sha256sum | cut -c1-20
```

From then on the launcher trusts this authority for this server only. **Prepare the browser** adds
it to the browsers of your account as an authority for websites: on Windows to the account's
certificate store, on Linux to Chromium and Firefox with `certutil` (package `libnss3-tools`).
After `nabsctl renew-certificates` the code is different and the launcher asks again.

## Finding the server in the network

**Other computers find it by themselves**, in the wizard or on the server's page, starts a small
service of your account (`nabs-announce.service` in systemd) that runs
[`nabsctl announce`](operations.md). It sends the server's name and port to the local network with
multicast DNS (`_nabs._tcp`), and nothing else. It is off until you turn it on. Launchers in the same network then
list the server under **Connect to an existing server**. Choosing it there is the same as typing its address: the
security code is still compared.

The server is reached under its name, for example `office.local`. Windows, macOS and most Linux
desktops find such names themselves. Where a computer does not, the launcher shows the line for its hosts file.
Another network (VPN, VLAN, internet) does not see the announcement; enter the address there. A
firewall on the server must let in the server's TCP port and, for the announcement, UDP port 5353.

If the service could not be allowed to run while nobody is signed in, run `sudo loginctl
enable-linger "$USER"` once.

## Files

Settings and compared certificates are in `~/.config/nabs-launcher` (Linux) or
`%APPDATA%\nabs-launcher\config` (Windows); the downloaded `nabsctl` and the messages of the last
operation in `~/.local/share/nabs-launcher`. Delete these folders to forget everything; servers and their
data stay untouched.

## Packages

The `Launcher` workflow builds these files and keeps them as artifacts of the run; it publishes nothing:

| File | For |
|---|---|
| `nabs-launcher-VERSION-windows-x64-setup.exe` | Windows, installs for one account without administrator rights; `/S` installs silently. |
| `nabs-launcher-VERSION-windows-x64-portable.zip` | Windows, without installation. |
| `nabs-launcher-VERSION-linux-x86_64.AppImage` | Linux with glibc 2.35 or newer; make it executable and start it. |
| `SHA256SUMS.txt` | Checksums of the three. |

The Windows files are not signed, so SmartScreen warns when they are downloaded with a browser. Uninstalling removes the program and its
menu entry; settings, a server and its data stay. An authority that **Prepare the browser** added is removed
in the browser's or Windows' certificate settings.

To publish a version, raise it in `crates/nabs-launcher/Cargo.toml`, download the artifact `nabs-launcher` of that
commit's run on `main`, check it on a computer and create the release by hand:

```sh
gh release create launcher-v0.1.0 --target COMMIT --latest=false --title "Launcher 0.1.0" nabs-launcher-0.1.0-* SHA256SUMS.txt
```

`--latest=false` matters: the newest *platform* release has to stay the latest one of this repository.
App catalogs that read a repository's latest release, such as ScienceCraft, therefore need the launcher's
releases in a repository of their own, tagged `v0.1.0`.

## Build

`cargo build --release -p nabs-launcher`. On Linux the program needs OpenGL and, under X11, `libxkbcommon-x11`, which
desktop distributions bring along.

To try the server pages with your own `nabsctl`, start the launcher with
`NABS_LAUNCHER_NABSCTL=/path/to/nabsctl`. `crates/nabs-launcher/packaging/pack.sh` makes the files
above from a Linux and a Windows build.
