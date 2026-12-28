# Roadmap

Pace: 1 hour a day, 2027–2030. The goal is a lightweight, user-friendly suite of
tools that run on Nix and Raspberry-Pi-class machines.

Unique angle: **an API tester where webhooks are part of the test, recorded and
replayable offline.**

## Year 1 (2027): Rust + the API tester CLI

- [x] Hermetic Nix build (crane): `nix build`, `nix flake check`
- [x] Send a request: `clap` for arguments + `reqwest`; print status, headers, body
- [x] Test files: requests + assertions (status, headers, JSON body)
- [x] Variables and chaining (use a value from one response in the next request)
- [x] **Local webhook catcher**: a small `axum` server that receives webhooks
      your app *sends*, with no public URL needed
- [x] **Wait for a webhook in a test**: e.g. `POST /payments`, then expect
      `payment.succeeded` within 10 s and assert on its body
- [x] **Record and replay webhooks**: save captured webhooks as fixtures in the
      repo and replay them in tests offline (hermetic)
- [x] **Signature checks**: verify and re-sign HMAC signatures (Stripe, GitHub,
      Shopify, …)

## Year 2 (2028): GUI, packaging, public release

- [ ] Tauri v2 desktop UI (frontend built with Bun): started with the webhook
      inspector (catch, live list, headers and body, save as fixture, replay
      with re-signing, open a folder of fixtures) and a Tests screen that runs
      test files with live per-test results
- [ ] Nix packaging for the GUI (crane + bun2nix)
- [ ] aarch64 cross-build for Raspberry Pi
- [ ] **Self-hosted webhook relay** (replaces smee.io): runs on your own Pi,
      reached through Tailscale Funnel or Cloudflare Tunnel, and forwards
      webhooks from outside services to a developer's machine. Needs hosting,
      abuse and security design.
- [ ] Webhook inspector in the GUI: live list, replay, edit and re-send
- [ ] Public release

## Year 3 (2029): Shared toolkit + first productivity app

- [ ] Extract a shared toolkit (UI, storage, sync) from the API tester
- [ ] First productivity app (Typst/IronCalc-based)

## Year 4 (2030): Suite + messaging

- [ ] Bring the apps together as a suite
- [ ] Messaging
