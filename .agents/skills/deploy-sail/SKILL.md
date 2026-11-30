---
name: deploy-sail
description: Help users get started with Sail, including first-project import, Boats, providers, portable project environment variables, and 1Password. Also deploy or upgrade a personal Sail server on Fly.io, configure release CI, pair devices, or request volume snapshots using deploy/fly/deploy.sh.
---

For a user getting started with Sail, read [Get started with Sail](../../../docs/user/getting-started.md). Guide them through the first successful project session even if Sail is already installed or deployed. Do not deploy a new server just to answer a setup question.

## Help the user get started

- Establish where the user wants to work. Sail Desktop can run sessions on their computer, and a personal Fly server manages Boats and paired computers. A Fly server cannot run coding sessions itself.
- Help them sign in to at least one coding provider in **Settings → Providers**, connect their Boat account if they want cloud sessions, and configure repository access in **Settings → Source control & issues**.
- On a client that shows the managing server's **Projects** catalog, use **Add project** once. Register a Git URL or import an existing local project. Configure the project there and choose **Run on Boat** to pick a size and reuse or create a Boat in the session flow. Connect it if prompted, then choose **Use this Boat** to prepare the checkout. **Auto** uses an available checkout or opens the Boat picker. Do not ask the user to create a machine in advance if the picker is available. **Run locally** uses an imported checkout on the managing computer. If the user already has a local checkout, import it instead of registering the same Git URL separately. If the catalog is unavailable, use the Welcome page or regular Add project flow. Moving an existing thread to a Boat can create its missing checkout automatically; manually adding projects to individual machines is optional prewarming.
- Ask what environment variables the project actually needs. Keep ordinary configuration and reusable setup commands in the repository. New Boat checkouts inherit the catalog's saved configuration; existing checkouts retain their settings. Do not promise ongoing synchronization of project settings between machines. For secrets, connect the user's 1Password Service Account in **Settings → Secrets**, then authorize each logical project's credential in the Projects catalog (or its managing environment on older builds) with the exact environment variable name and **Auto-use** enabled. Explain that Sail sends only authorized project credentials to the associated checkout, not the 1Password token.
- Explain the difference between a one-time copy of ignored `.env` files and ongoing project credential sync. If a project was cloned directly on a Boat, do not promise managing-host credential sync unless the Boat has a recorded source project. Use the guide's alternatives for that case.
- Help them start a thread on the intended machine and verify that a new project terminal has the required variables without printing their values. Let the agent inspect the repository's existing setup instructions. For repeatable commands, use **Settings → Projects → Actions → Add action** and the worktree setup toggles. Do not require users to create or edit `t3.json`; importing existing repository actions is optional. Explain worktrees and how to reach the same workspace from another device.

Use private credential fields or `request_secret` if available. Never ask the user to paste secret values into chat. For detailed credential setup and troubleshooting, see [Secrets](../../../docs/user/secrets.md).

## Deploy or manage a Fly server

Use [the Fly deployment guide](../../../docs/user/self-host-fly.md) for prerequisites, pricing, and recovery. Run the script from the user's Sail checkout with their chosen app name.

- A Fly.io Sail server runs as a **control plane** (`SAIL_LOCAL_SESSIONS=off`, `shared-cpu-1x` / `1 GB` RAM / `3 GB` volume): it manages **Boats**, synced preferences, device access, and synced provider credentials (`Settings → Providers`), and does **not** run coding sessions, local projects, or local terminals on the Fly VM. Mention that coding sessions run on Boat machines (set up during onboarding or from **Boats**) or on a paired Local computer.
- Deploy or upgrade with `deploy/fly/deploy.sh --app NAME`. Pass the requested `--region`, `--image`, `--build`, or `--password-file` when deploying.
- Use `--setup-ci` (optionally `--repo OWNER/REPO`) to configure GitHub Actions release CI so `.github/workflows/release.yml` automatically deploys the updated web version to Fly.io alongside the desktop release in the same CI flow.
- Use `--pair` for fresh pairing links from a running deployment and `--snapshot` to request a volume snapshot.
- Use `--dry-run` when the user asks for a preview.
- If the script reports a Fly authentication failure, stop and ask the user to run `fly auth login` in their own terminal. Resume after they confirm.
- On a fresh deploy (or an upgrade where no password is configured yet), the script stages a generated `SAIL_INITIAL_OWNER_PASSWORD` Fly secret and prints `Sail URL:` and `Initial password:` along with pairing links. Hand the **Sail URL** (`https://NAME.fly.dev`) and **Initial password** (in inline code) directly back to the requesting user in your reply so they can sign in right away in any browser with no pairing token or 5-minute expiry.
- If you also share the `sail://` desktop pairing link, render it as inline code rather than a Markdown hyperlink (many chat clients strip custom URL schemes from Markdown links), and include the HTTPS pairing link as well. Keep the initial password, pairing links, QR code, and `FLY_API_TOKEN` out of shared logs, commits, PRs, screenshots, and public reports.
- Tell the user the initial password works immediately for future sign-ins and can be changed anytime in **Settings → Sharing & access** (or reset later using `--pair` if forgotten). Never ask the user to paste their own personal password into chat; point them to `--password-file` if they want to supply one from a local file.

## First-Time Setup: Release CI (Web + Desktop Together)

When setting up a user's Sail project for the first time, immediately after deploying the Fly.io app with `deploy/fly/deploy.sh --app NAME`, configure GitHub Actions so future releases automatically roll out the **web version on Fly.io** alongside the **desktop builds** in [`.github/workflows/release.yml`](../../../.github/workflows/release.yml):

1. Run `deploy/fly/deploy.sh --app NAME --setup-ci` (pass `--repo OWNER/REPO` if the target GitHub repository differs from the current checkout's default `gh` repo).
   - This verifies the Fly app and its `sail_data` volume exist, mints a least-privilege app-scoped Fly deploy token, pipes it directly into the `FLY_API_TOKEN` GitHub Actions repository secret (without printing it), and sets the `SAIL_FLY_APP` repository variable to `NAME`.
   - If `gh` reports a GitHub authentication failure, stop and ask the user to run `gh auth login` in their terminal, then resume. If the user does not have permission to set repository secrets/variables (for example, they cloned upstream without forking), tell them CI auto-deploy was skipped and can be configured once they point `--repo` at their own fork.
2. Check existing GitHub releases first (`gh release list -L 3`) and **ask the user** whether they want you to run a GitHub release of Sail now. Do **not** trigger a release automatically without asking, because a release may already be published.
   - If a release already exists, show them the latest release URL and desktop install command (`curl -fsSL https://github.com/<owner>/<repo>/releases/latest/download/install-desktop.sh | sh`) and ask whether they want to use it or publish a fresh release.
   - If the user asks you to run a release, trigger [`.github/workflows/release.yml`](../../../.github/workflows/release.yml) via `gh workflow run release.yml --ref main` (optionally passing `-f version=<version>`) or by pushing a `v<version>` tag (`git tag v<version> && git push origin v<version>`). Because `SAIL_FLY_APP` and `FLY_API_TOKEN` are configured, that single workflow run publishes the desktop artifacts, Linux CLI archives, and server container image, and deploys the new web version to `https://NAME.fly.dev`.
   - Once the release workflow finishes, give the user the GitHub Releases link (`https://github.com/<owner>/<repo>/releases/latest`), the `install-desktop.sh` download command (`curl -fsSL https://github.com/<owner>/<repo>/releases/latest/download/install-desktop.sh | sh`), and their updated Sail web URL (`https://NAME.fly.dev`).

After deployment, continue with [Help the user get started](#help-the-user-get-started). Release CI and a working sign-in page do not mean the user has a usable coding project yet.
