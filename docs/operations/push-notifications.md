# Turning on push notifications (CLD-005, P3-T10)

Push is off until the owner provides the keys, and each half works without
the other. `canopy-workers` logs which are on when it starts:

```
push notifications platforms=["fcm", "apns"]
```

## Android: Firebase

1. In the [Firebase console](https://console.firebase.google.com), create a
   project and add an Android app with the Tendrix app's package name.
2. **Project settings → Service accounts → Generate new private key.**
3. Save the file as `infra/canopy/push/fcm.json`.

## iOS: Apple

Needs a paid Apple Developer account.

1. **Certificates, Identifiers & Profiles → Keys → +**, tick *Apple Push
   Notifications service*. The `.p8` file can be downloaded once.
2. Save it as `infra/canopy/push/apns.p8`.
3. In `infra/canopy/.env`:

   ```
   CANOPY_APNS_KEY_ID=   # shown next to the key
   CANOPY_APNS_TEAM_ID=  # Membership details
   CANOPY_APNS_TOPIC=    # the app's bundle id
   CANOPY_APNS_URL=      # https://api.sandbox.push.apple.com for a build from Xcode
   ```

## Then

The service runs as user 10001 and has to be able to read the files:

```sh
sudo chown 10001 infra/canopy/push/fcm.json infra/canopy/push/apns.p8
sudo chmod 400 infra/canopy/push/fcm.json infra/canopy/push/apns.p8
docker compose -f infra/canopy/docker-compose.yml up -d --force-recreate canopy-workers
```

A key file that is there and cannot be used stops `canopy-workers`, commands
and weather included, and the log says which file. Git ignores everything in
`push/`, and the daily backup does not include it: keep your own copy.

## What is sent

* To every phone of everybody at the site, guests included, while their
  access lasts.
* Routine notifications for up to 4 hours after they happened, safety alarms
  for 24 hours after they arrive. Quiet hours are the hub's (HUB-025).
* Android channel `safety` or `updates` (the app has to create both), and
  `time-sensitive` on iOS for safety alarms. That level needs the *Time
  Sensitive Notifications* capability in the app.
* With it: `site_id`, `kind`, `at` and, for a zone, `zone`, all as strings,
  so that the app can open the right screen.

## When nothing arrives

`docker compose logs canopy-workers` shows each refusal in the service's own
words. `BadDeviceToken` usually means a sandbox build and the production
server, or the reverse. Phones stay registered through a refusal; one is
forgotten only when its service says that the app is gone.
