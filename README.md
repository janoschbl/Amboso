<div align="center">

<img src="assets/app.svg" width="96" height="96" alt="Amboso icon">

# Amboso

**A native desktop client for Forgejo. Notifications, pull requests and issues in tabs.**

Rust · GPUI · Linux

![Linux](https://img.shields.io/badge/Linux-desktop-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-GPUI-000000?logo=rust&logoColor=white)
![Forgejo](https://img.shields.io/badge/Forgejo-client-FB923C?logo=forgejo&logoColor=white)
![MIT licence](https://img.shields.io/badge/Licence-MIT-ce6a3b)

[Install](#install) · [Keys](#keys) · [T3 Code](#t3-code) · [Limits](#limits)

</div>

---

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

---

You enter your server, sign in through the browser, and that's it. The name is Esperanto for anvil,
because Forgejo comes from the word for forge.

## What it does

- **The inbox starts with what waits for you.** A pull request waits when somebody else had the last
  word or your review is requested, whether or not there is a notification for it. "Hide until
  something new" in the right click menu puts it aside.
- **Open tabs stay current.** New comments, reviews, pushes and checks show up within a few seconds.
  If you are at the end of the conversation, it follows along.
- **A click lands on the exact comment.** Mentions of you are highlighted. Desktop notifications do
  the same while the app runs.
- **Reviews work without the browser.** You get the conversation, files with syntax colours, commits,
  checks and line comments. You can approve, request changes, merge, close and reopen.
- **Pulls** lists your own, the ones you were asked to review and the ones you took part in.
- **Tabs are like in a browser.** They shrink, and they survive a restart. A repository tab turns into
  the pull request you open from it.
- German or English, dark or light.

## Install

There is no finished download yet, so you build it yourself. You need Linux and a recent stable
[Rust](https://rustup.rs) (I use 1.99).

```bash
git clone https://github.com/janoschbl/amboso
cd amboso
scripts/install.sh
```

The script makes a release build and adds Amboso to your app launcher. The program stays in this
folder, so don't delete it afterwards.

## Keys

| Keys | Action |
| --- | --- |
| Ctrl K | Search and open |
| Ctrl Tab, Ctrl 1 to 9 | Switch tabs |
| Ctrl W, Ctrl Shift T | Close a tab, bring it back |
| Ctrl R | Refresh |
| Alt 1 to 4 | Inbox, pulls, issues, repositories |
| Ctrl Enter | Send a comment |

Type `@` in a comment for people, `@pr123` or `#123` for pull requests, `@issue123` for issues. Words
from a title work too. Enter or tab takes the marked one, escape closes the list.

Drag the edge of the list to resize it, double click to reset.

## T3 Code

Every pull request and issue has two buttons for [T3 Code](https://github.com/pingdotgg/t3code), also
in the right click and share menus:

- **Ask in T3** opens a draft in T3 Code with the link filled in. Add your text or press enter.
- **Do in T3** starts an agent right away. It does what the newest comments ask, pushes to the branch
  of the pull request and replies there in your name. It never merges.

Right click a single message, review or code comment and both are about just that message.

Both use the T3 Code project whose git remote is this repository. "Choose folder for T3 Code" in the
same menu sets another one. T3 Code has to run on the same machine.

## Sign-in

Amboso uses OAuth with PKCE and the client id that every Forgejo ships for the command line tool
`tea`. That is why the server's consent page says "tea". Nobody has to register an application. If a
server has that application disabled, an access token works too. The login is kept in the system
keyring, or in a file only you can read if there is no keyring.

## Limits

- Notifications arrive only while the app is running. It asks the server every 30 seconds.
- It does not edit or delete comments, react with emoji, or create issues and pull requests. "Open in
  browser" in the share menu leads to the page that does.

## Development

```bash
cargo run
cargo test
```

- `AMBOSO_CONFIG_DIR=<path>` starts a separate instance with its own login.
- `AMBOSO_DIFF_REPO=<path> cargo test agrees_with` checks the diff parser against the history of
  another repository.
- `scripts/seed.py` fills an empty test server.

## Credits

The colours follow [Rusty Teams](https://github.com/danieldaeschle/rusty-teams). Icons are
[Octicons](https://github.com/primer/octicons) (MIT). Fonts are Google Sans Flex and JetBrains Mono
(SIL Open Font License). The licence texts are next to the files in `assets`.

## Licence

[MIT](LICENSE)
