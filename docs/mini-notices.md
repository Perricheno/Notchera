# Mini notices

On Windows, the closed island says in one line what just happened, for about two seconds, and goes back to what it showed. Settings, **Pop-ups**, has a switch for each kind; all are on except **App opened**. With every switch off nothing runs.

- **Copied:** Windows says when the clipboard changes. Only the formats are looked at, never a picture or a file. A text of up to 2,000 characters is checked in memory for being a link and forgotten at once. Nothing shows for what a program marks as private, as password managers do, or for Notchera's own copies. This works with the Clipboard history off.
- **Screenshot saved, Download finished:** Windows says when a file appears in the Screenshots and Downloads folders, wherever they were moved. A download shows once it has its final name. Folders inside them are not looked at. A screenshot that is copied and saved is one notice.
- **USB drive:** Windows says when a volume arrives; discs and network drives don't count.
- **Keyboard layout, Caps Lock:** Windows tells no other program of these. A keyboard hook or raw input would see every key, so neither is used. Instead Notchera asks twice a second whether there was any input, and only then what the layout and Caps Lock are; after ten quiet seconds, every two seconds. This rests while the PC is locked, the display is off, a full-screen app is in front or battery saver is on.
- **App opened:** Windows' shell says when a window is made. It counts when the app had no other window.

One shows at a time. The same thing again is one notice, at most four wait, and what has waited five seconds is dropped. Dictation, recordings, other pop-ups and [Code today](code-today.md) go first. Nothing shows over a full-screen app or while the island is open, and it isn't shown later. On Windows 11 they are quiet while Do not disturb is on; Windows 10 doesn't tell programs, so there they show.

**Not seen:** a change between two layouts of one language, the layout in some console windows, screenshots saved elsewhere by other programs, and, while the Downloader is busy, other files that arrive in Downloads.
