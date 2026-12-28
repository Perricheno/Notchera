# Calendars and the iPhone link

Neither needs an account or anyone's server.

## Calendars from a link

Settings > Calendar > Paste link takes an `https://` or `webcal://` ICS link:
Google's "Secret address in iCal format", a public iCloud calendar, or a
published Outlook calendar.

- The link is a key to that calendar. It is stored encrypted for your Windows
  user (DPAPI), shown masked, and never written to settings or the log.
- The PC reads it straight from the calendar's server every 30 minutes while
  you are using it. The last good copy is kept, encrypted, for offline.
- Changes can take a while to appear in the link itself, especially Google's.
- Repeating events with rules calendar apps don't normally write (by the
  hour, by week number) show on their first date only.

## iPhone (Apple Health, battery, shared text)

Settings > iPhone > Connect iPhone shows a QR code. The page it opens has the
address, the phone's key and the steps for Apple's Shortcuts app.

- **It is plain HTTP on your home network, not encrypted.** Someone else on
  that network could read what is sent, including the key, and then send
  made-up readings. They cannot read anything from the PC. Use it on a network
  you trust, and remove the phone if in doubt. Requests are not signed:
  Shortcuts has no practical way to do it.
- The PC listens only on its private address, only while Windows has the
  network marked Private (checked every minute), and only while receiving is
  on. No router ports are opened and no firewall rule is added; Windows may ask
  the first time.
- A phone's first send waits until you press Allow on the PC.
- The last 90 days of readings stay on the PC, encrypted, with a delete button.
- iOS keeps Health data locked while the iPhone is locked, so automations work
  best when they run while you are using the phone.
