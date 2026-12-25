# AI Agent Room in Rust

The desktop app as a native program. It draws its own window: there is no web page and no browser engine in it. It uses the
same rooms, workstreams and settings as the Electron app, in the same folder, but the two can't have it open at the same time.
The first time it opens that folder, it keeps a copy of what was there in `before-rust`.

| Folder | What is in it |
| --- | --- |
| `core` | Rooms, settings and saved keys, and the rules for memory, plans and tasks |
| `agents` | Claude, ChatGPT, Gemini, Ollama and OpenRouter, and the connections to phones and other PCs |
| `engine` | Runs, workstreams, reviews, commands, project files, and what phones and other PCs may do |
| `desktop` | The window |
| `parity` | Makes the examples that check that `core` and `engine` do the same as the Electron app |
| `package` | The installers |

```powershell
cargo test --workspace
cargo run -p agent-room-desktop -- --data C:\some\folder
```

`--data` opens another folder than your own rooms. Without it, the app opens the ones of the Electron app.

On Windows, closing the window leaves the app running with an icon near the clock: agents go on, and phones and other PCs stay
connected. Click the icon, or start the app again, to bring the window back. Right-click it to quit. **Settings → General →
Background** turns this off. On macOS and Linux the app still ends with its window. A build can't replace the program while it
runs, so quit it first.

## Installers

The workflow **Rust app** (`.github/workflows/rust-app.yml`) builds and starts them on Windows, macOS and Linux. Start it by
hand on GitHub. With a tag, it also adds them to that release, or makes a draft release.

| System | Files | Updates |
| --- | --- | --- |
| Windows | `…-windows-x64-setup.exe`, and the program by itself | Installs them itself when you choose Update |
| macOS | `…-macos-arm64.dmg`, `…-macos-x64.dmg` | Opens the release page |
| Linux | `…-linux-x64.deb`, and the program by itself | The program by itself installs them; the `.deb` opens the release page |
