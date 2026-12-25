# AI Agent Room for Android

Follow and steer AI Agent Room on all your PCs from your phone, wherever you are. The agents keep running on the PCs. The first screen shows every PC, the commands waiting for your OK and what each agent is doing. A room shows the conversation, a side chat, the tasks on a board, and an overview with the agents, changed files, tokens and setup. **New** starts a workstream or a room on any of the PCs. **GitHub** has the issues, pull requests and releases of the projects you added on a PC. The phone sends messages, approves or declines commands, and stops or continues work.

The phone reaches each PC through [Tailscale](https://tailscale.com/), and pairs with a code shown on that PC. See [Phone](../docs/GUIDE.md#phone) in the guide for how the PC side works.

## Pair your PCs

1. Install Tailscale on the PC and on the phone, and sign in to both with the same account.
2. On the PC, open AI Agent Room → **Settings → General**, turn on **Let phones and other PCs connect**, and choose **Pair a phone or PC**.
3. Download `AI-Agent-Room-<version>-android-arm64.apk` from the [latest release](https://github.com/bc160201983/AI-Agent-Room/releases/latest) on the phone and open it. Allow your browser to install apps when Android asks. It needs Android 7 or later. Then enter the address and code the PC shows. The code works once, for 10 minutes.

For another PC, do the same there, then tap **Add a PC** on the phone. A phone paired before the app followed several PCs keeps its pairing.

The app keeps each PC's address and key in Android's encrypted storage. Open a PC and choose **Remove from this phone** in its menu to forget them, which also takes the phone off that PC's list. **Remove** on the PC shuts the phone out at once.

## Alerts

The app alerts you when an agent wants to run a command and when work finishes or stops in a room you aren't looking at. The alert says which PC the room is on, and tapping it opens the room. By default this works while the app is open. If Android doesn't let the app show alerts, its settings say so. **Stay connected in the background** in the app's settings keeps the app running in the background with a quiet notification, so alerts still arrive. Android may delay them while the phone is idle, and closing the app from Recents disconnects it.

## Build

You need [Flutter](https://docs.flutter.dev/get-started/install) 3.50 or newer, the Android SDK command-line tools with SDK platform 37, Build Tools 36 and NDK 28.2, and a JDK 17 or newer. Tell Flutter where the SDK and JDK are with `flutter config --android-sdk <path> --jdk-dir <path>`, then:

```sh
cd mobile
flutter pub get
flutter build apk --release
```

The download is built with `--target-platform android-arm64 --split-per-abi`. The APK is written to `build/app/outputs/flutter-apk/app-release.apk`. Install it on the phone and allow installs from that source when Android asks. Release builds are signed with the debug key of the computer that built them, so later versions must be built on the same computer to install over the first one. The same goes for the download: your own build can't replace it, and you have to remove one before you install the other.

## Tests

```sh
flutter analyze
flutter test
```

| Test | What it checks |
| --- | --- |
| `test/widget_test.dart` | The screens with made-up PCs, also on small phones, with large text and with the keyboard open |
| `test/new_test.dart` | Starting a workstream or a room: what each choice asks the PC for, and what an older or unreachable PC shows |
| `test/github_test.dart` | Issues, sorting, pull requests, releases and the GitHub part of a room: what each choice asks the PC for |
| `test/drafts_test.dart` | Which unsent words stay, and which go once they are sent |
| `test/state_test.dart` | Several PCs at once, against stand-in PCs on this computer: one going off and coming back, alerts, removing, renaming and pairing again |
| `test/markdown_test.dart` | How replies are formatted |
| `test/api_test.dart`, `test/pcs_e2e_test.dart` | The PC app's real phone server, with one PC and with several |
| `test/connect_test.dart` | Connecting a room to GitHub and making a repository: what goes there, private or public, a refusal, a lost answer and older PC apps |
| `test/github_e2e_test.dart` | GitHub on the PC app's real phone server, with a stand-in for GitHub's program behind it |
| `test/pictures_test.dart`, `test/pictures_more_test.dart`, `test/pictures_github_test.dart` | Draw the screens to PNG files in the folder named by `PHONE_PICTURES` |

The real phone server is `rust/engine/src/phones.rs`. In `rust/`, `cargo test -p agent-room-engine --lib -- phone_app --ignored --nocapture` runs it with a stand-in app behind it for 50 seconds and prints `address=code`. Set `PHONE_APP_PCS=3` for several, and `PHONE_E2E_PCS` to what each prints, separated by commas, for `test/pcs_e2e_test.dart`. For one PC, `test/api_test.dart` takes `PHONE_E2E` as its address and `PHONE_CODE` as its code. `test/github_e2e_test.dart` takes `PHONE_GITHUB` as `address=code` of a PC app that runs with `AGENT_ROOM_GH` set to a stand-in for `gh`, and `PHONE_CREATE` for one whose rooms aren't on GitHub yet. Without them those tests are skipped, and so are the pictures.

## Layout

| File | What's in it |
| --- | --- |
| `lib/api.dart` | Pairing, requests to the PC and its event stream |
| `lib/state.dart` | The paired PCs, each with its connection, rooms and approvals |
| `lib/github.dart`, `lib/desk.dart` | What a PC knows about a project on GitHub, and what is asked of it |
| `lib/screens/` | Home, a PC, a room, a new room, GitHub, settings and pairing |
| `lib/drafts.dart` | Words that were written but not sent yet |
| `lib/widgets.dart` | The PC screens, work cards, room rows and approval cards |
| `lib/form.dart` | Rows, choices and sheets for the page that starts work |
| `lib/markdown.dart` | Formats the agents' replies |
| `lib/ui.dart` | Colours, text styles and small shared pieces |
| `lib/notify.dart` | Alerts and the background connection |
| `android/app/src/main/kotlin/` | The service that keeps the app connected in the background, and opening links |
