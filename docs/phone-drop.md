# Phone drop

Open **Shelf → phone**. Scan the page code to use your existing network.
For a direct link, choose **Fast mode** before scanning.

1. Scan the Wi-Fi code and accept the phone’s request to join.
2. If the code hasn’t changed, click **I joined** on the PC.
3. Scan the page code. Keep the phone unlocked and the page visible.
4. Choose files and tap **Send**, then **Accept** on the Shelf. To go the other way, put files on the Shelf and tap **Save** on the phone.
5. Click **Done** when finished. **Stop** during a transfer closes the panel and interrupts the transfer.

Both codes are private. Anyone with the page link and network access can
download the offered files. Uploads require approval. The page uses local
HTTP and the browser’s native file upload and download paths. A download
meter measures bytes sent by the PC. Check Downloads on the phone to confirm
the save, especially after locking the screen or losing the connection.

## What Fast mode changes

Windows Mobile hotspot shares the PC’s internet while the phone is connected.
Notchera selects a physical internet connection with a gateway, preferring
Ethernet. It never selects a VPN tunnel as the source. System-wide VPN filters
can still affect traffic. Notchera leaves VPN, firewall, radio, routing and
Windows hotspot timeout settings alone.

Fast mode requests 5 GHz without requesting priority over home Wi-Fi. When
Windows exposes the hotspot channel the panel reports the band. If the
adapter has to share a slower channel, try Ethernet as the PC’s uplink.
The server binds only to the newly active hotspot IPv4 address. If the address
is ambiguous the attempt ends. An already-running hotspot is left alone.

The [per-session Windows API](https://learn.microsoft.com/en-us/uwp/api/windows.networking.networkoperators.networkoperatortetheringmanager.starttetheringasync)
keeps the saved network settings intact. Older Windows versions temporarily
change the hotspot name, key and band and restore all three after stop.
Before making changes the app writes a DPAPI-protected recovery record in
its local cache. Closing the panel, leaving the Shelf, ten idle minutes,
or quitting ends the session. A normal launch after a crash retries cleanup.
The app checks the profile and random credentials before stopping the hotspot.
If Windows denies control or ownership can’t be verified, check **Settings →
Network & internet → Mobile hotspot**. Cleanup failures retain the recovery
record for the next launch.

## Reproduce the server measurements

From the workspace root run

```powershell
cargo run -j 4 --offline --release --target-dir target/phone-bench -p poni-core --example phone_bench -- 3
```

Use the same example with argument `1` on the previous server to reproduce
the serial baseline. Using `1` on the current code isolates the effect of
concurrency. Allow 1 GB of free disk space plus build output. The example
creates a temporary inbox under `target`, transfers one batch at a time,
then removes the files. The clock starts after approval and includes
disk sync and final placement. Downloads read the just-uploaded files with
a warm cache. Both endpoints share a process. Windows counters report
process CPU cycles and cumulative peak working set at the end of each phase.

Medians of three paired Windows loopback runs, before → after

| Transfer | MB/s | Million cycles | Peak MiB |
| --- | ---: | ---: | ---: |
| 1 × 1 GB upload | 1,008 → 1,135 | 3,209 → 2,740 | 5.61 → 5.48 |
| 1 × 1 GB download | 565 → 2,546 | 8,640 → 1,556 | 5.61 → 5.50 |
| 200 × 3 MB upload | 312 → 696 | 5,339 → 5,058 | 5.96 → 6.98 |
| 200 × 3 MB download | 183 → 2,431 | 13,809 → 2,980 | 5.96 → 7.71 |

These figures measure the Rust HTTP server over loopback. Phone storage,
browser behavior, Wi-Fi conditions and the adapter’s simultaneous station
and hotspot support all affect actual phone speeds.
