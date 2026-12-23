# AI Agent Room for Android

Follow and steer AI Agent Room on your PC from your phone, wherever you are. The agents keep running on the PC. The phone shows each room and what every agent is doing, the conversation and a workstream's tasks. It sends messages, approves or declines commands, and stops or continues work.

The phone reaches the PC through [Tailscale](https://tailscale.com/), and pairs with a code shown on the PC. See [Phone](../docs/GUIDE.md#phone) in the guide for how the PC side works.

## Pair the phone

1. Install Tailscale on the PC and on the phone, and sign in to both with the same account.
2. On the PC, open AI Agent Room → **Settings → General**, turn on **Let phones and other PCs connect**, and choose **Pair a phone or PC**.
3. Install the app on the phone, and enter the address and code the PC shows. The code works once, for 10 minutes.

The app keeps the PC's address and its key in Android's encrypted storage. **Unpair this phone** in the menu forgets them. **Remove** on the PC shuts the phone out at once.

## Alerts

The app alerts you when an agent wants to run a command and when work finishes or stops in a room you aren't looking at. Tapping an alert opens the room. By default this works while the app is open. **Stay connected in the background** in the menu keeps the app running in the background with a quiet notification, so alerts still arrive. Android may delay them while the phone is idle, and closing the app from Recents disconnects it.

## Build

You need [Flutter](https://docs.flutter.dev/get-started/install) 3.50 or newer, the Android SDK command-line tools with SDK platform 37, Build Tools 36 and NDK 28.2, and a JDK 17 or newer. Tell Flutter where the SDK and JDK are with `flutter config --android-sdk <path> --jdk-dir <path>`, then:

```sh
cd mobile
flutter pub get
flutter build apk --release
```

The APK is written to `build/app/outputs/flutter-apk/app-release.apk`. Install it on the phone and allow installs from that source when Android asks. Release builds are signed with the debug key of the computer that built them, so later versions must be built on the same computer to install over the first one.

## Tests

```sh
flutter analyze
flutter test
```

`test/widget_test.dart` checks the pairing screen, the room list and how rooms from the PC are read. `test/api_test.dart` also talks to the PC app's real phone server. Run the server from `electron/services/phoneRemote.ts` with a fake app behind it on this computer, then set `PHONE_E2E` to its address, such as `127.0.0.1:47999`, and `PHONE_CODE` to the pairing code it shows. Without them that test is skipped.

## Layout

| File | What's in it |
| --- | --- |
| `lib/api.dart` | Pairing, requests to the PC and its event stream |
| `lib/state.dart` | The connection, reconnecting, the room list and approvals |
| `lib/screens/` | Pairing, the room list and a room |
| `lib/notify.dart` | Alerts and the background connection |
| `android/app/src/main/kotlin/` | The service that keeps the app connected in the background |
