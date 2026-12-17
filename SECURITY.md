# Security

## Versions

Pre-release project. There are no supported versions yet.

## Reporting

Use the repository's GitHub Security Advisories. Do not open a public issue
with sensitive details.

## Rules

- Do not commit `CAM_PASS`, `device_password`, cookies, tokens or HAR/PCAP files.
- Do not commit video, snapshots or frames from the camera.
- The local password lives in `~/.config/wifi_cam.env` (600), outside the repo.
- The app configuration lives in `~/.config/camdirect-local/config.toml` (600).
- Do not expose the camera to the internet or open router ports.
- The app is LAN-only.
- Before publishing the repo, replace IP, MAC, P2P ID and host data with
  placeholders.

## Scope

The app talks to the user's camera on their local network. It includes no
cloud, P2P relay or telemetry.
