<div align="center">

<img src="assets/app.svg" width="96" height="96" alt="Amboso icon">

# Amboso

**A native desktop client for Forgejo. Notifications, pull requests and issues in tabs.**

![Linux](https://img.shields.io/badge/Linux-desktop-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-GPUI-000000?logo=rust&logoColor=white)
![Forgejo](https://img.shields.io/badge/Forgejo-client-FB923C?logo=forgejo&logoColor=white)
![MIT licence](https://img.shields.io/badge/Licence-MIT-ce6a3b)

[Setup](#setup) · [Features](#features) · [Credits](#credits)

</div>

<div align="center">

<img src="docs/conversation-dark.png" width="880" alt="The inbox on the left, an open pull request with its conversation, reviews and checks on the right">

<sub>The inbox next to an open pull request. This is the real app with demo data from a local test server.</sub>

</div>

<table width="100%">
<tr>
<td width="50%" align="center"><img src="docs/files.png" width="100%" alt="The files view of a pull request with a line comment inside the diff"></td>
<td width="50%" align="center"><img src="docs/conversation-light.png" width="100%" alt="The same pull request in the light theme"></td>
</tr>
<tr>
<td width="50%" align="center"><sub>Files with line comments</sub></td>
<td width="50%" align="center"><sub>Light theme</sub></td>
</tr>
</table>

> [!NOTE]
> Unofficial, not affiliated with Forgejo. It uses your server's Forgejo API with the sign-in of the
> `tea` command line tool, and either can change with a new release.

The name is Esperanto for anvil, because Forgejo comes from the word for forge.

## Setup

There is no finished download yet, so Amboso is built on your machine. It runs on Linux.

### With an agent

Paste this into your coding agent:

```text
Install Amboso from https://github.com/janoschbl/amboso on this machine.
Read the README first. Clone the repository to a folder where it can stay, because
the installed app runs from there. Make sure a recent stable Rust is installed,
then run scripts/install.sh. If the build fails on a missing system library,
install it and run the script again. Ask me before you use sudo. When you are
done, tell me where the folder is and how to start the app.
```

### By hand

You need git and a recent stable [Rust](https://rustup.rs) (I use 1.99).

```bash
git clone https://github.com/janoschbl/amboso
cd amboso
scripts/install.sh
```

The script makes a release build and adds Amboso to your app launcher. The program stays in this
folder, so don't delete it afterwards. To update, run `git pull` and the script again.

Then start Amboso, enter your server and sign in through the browser.

## Features

<details>
<summary><b>Inbox and notifications</b></summary>

- Pull requests that wait for your answer come first: somebody else had the last word or your review
  is requested, with or without a notification
- "Hide until something new" in the right click menu puts one aside
- Both groups fold away, and read notifications can be shown or hidden
- Mentions of you are highlighted
- Desktop notifications open the exact comment. On Omarchy that also works after the popup is gone
  or the app is closed

</details>

<details>
<summary><b>Pull requests and issues</b></summary>

- Conversation, commits, checks and files with syntax colours
- Line comments, approve, request changes, merge, close and reopen
- Reviewers with their verdict, assignees and participants next to the conversation
- Lists of your own pull requests, the ones to review and the ones you took part in
- `@` in a comment completes people, `@pr123` or `#123` pull requests, `@issue123` issues, and words
  from a title work too

</details>

<details>
<summary><b>Tabs</b></summary>

- Like in a browser: they shrink and survive a restart
- A conversation opens at its newest entry
- New comments, reviews, pushes and checks show up within a few seconds, and at the end of a
  conversation the view follows along
- A repository tab turns into the pull request you open from it

</details>

<details>
<summary><b>Agents (T3 Code)</b></summary>

Buttons on every pull request and issue for [T3 Code](https://github.com/pingdotgg/t3code), also in
the right click and share menus. T3 Code has to run on the same machine.

- **Ask in T3** opens a draft with the link filled in
- **Do in T3** starts an agent right away. It does what the newest comments ask, pushes to the branch
  of the pull request and replies there in your name. It never merges
- On a single message, review or code comment, both are about just that one
- Both use the T3 Code project whose git remote is the repository. "Choose folder for T3 Code" sets
  another one

</details>

<details>
<summary><b>Keyboard</b></summary>

| Keys | Action |
| --- | --- |
| Ctrl K | Search and open |
| Ctrl Tab, Ctrl 1 to 9 | Switch tabs |
| Ctrl W, Ctrl Shift T | Close a tab, bring it back |
| Ctrl R | Refresh |
| Alt 1 to 4 | Inbox, pulls, issues, repositories |
| Ctrl Enter | Send a comment |

</details>

<details>
<summary><b>Sign-in</b></summary>

- OAuth with PKCE and the client id that every Forgejo ships for `tea`, so the consent page says
  "tea" and nobody has to register an application
- An access token works if a server has that application disabled
- The login is kept in the system keyring, or in a file only you can read if there is no keyring

</details>

<details>
<summary><b>App</b></summary>

- Native Rust and GPUI, one window per user
- Dark or light, English or German
- Drag the edge of the list to resize it, double click to reset

</details>

## Limits

- Notifications arrive only while the app is running. It asks the server every 30 seconds.
- It does not edit or delete comments, react with emoji, or create issues and pull requests. "Open in
  browser" in the share menu leads to the page that does.

## Development

```bash
cargo run
cargo test
```

<details>
<summary><b>Test instance and scripts</b></summary>

- `AMBOSO_CONFIG_DIR=<path>` starts a separate instance with its own login
- `AMBOSO_DIFF_REPO=<path> cargo test agrees_with` checks the diff parser against the history of
  another repository
- `scripts/seed.py` fills an empty test server

</details>

## Credits

Amboso is based on [Rusty Teams](https://github.com/danieldaeschle/rusty-teams) by Daniel Däschle, a
native Teams client that is well worth a look.

Icons are [Octicons](https://github.com/primer/octicons) (MIT). Fonts are Google Sans Flex and
JetBrains Mono (SIL Open Font License). The licence texts are next to the files in `assets`.

## Licence

[MIT](LICENSE)
