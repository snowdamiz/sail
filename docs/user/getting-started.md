# Get started with Sail

Set up your first coding project, give its agents access to the credentials they need, and run a thread on your computer or a Boat.

## Choose where your code runs

- To work on your computer, [install Sail Desktop](../../README.md#install-on-macos-via-cli-no-app-signing-required) and open Sail. You can start without a cloud server.
- To work in the cloud, connect your Boat account in **Boats**. On clients with the session size picker, you can choose **Run on Boat** when starting a thread, choose a size, and reuse an existing machine or create a new one there. Connect the machine if prompted. Older clients use **Boats → New machine** instead.
- To keep Sail available when your computer is off, [run a personal Sail server on Fly.io](self-host-fly.md). Sign in to its web address from your browser or Sail Desktop. The Fly server manages Boats and settings. Your code, agents, and terminals run on a connected Boat or computer instead.

## Connect your coding agent and Git account

1. Open **Settings → Providers** on the managing host. Enable a provider you use, such as Codex or Claude Code, and follow its setup or sign-in instructions. Supported provider credentials sync to managed Boats. Check that your provider is ready on the machine where the thread runs.
2. Open **Settings → Source control & issues**. Configure your Git host account and select **Rescan**. To clone private repositories, the target machine must also have Git access to the repository. Boat's GitHub login must have permission to clone your private GitHub repositories. See [Source control](source-control.md) for other authentication options.

## Import your first project

If you use a personal Sail server, you can add a project before you have a Boat.

1. Select **Add project** and paste your Git repository URL. Sail suggests a name from the URL. For an existing local checkout, use **Import existing local projects** instead.
2. If the project needs credentials, open **Project settings** and authorize them before starting.
3. Select **Start on Boat**. Choose an existing Boat, or pick a size and select **Create new Boat**. Connect the machine if prompted, then select **Use this Boat**.
4. Once Sail prepares the checkout, start your thread. A project with no checkout remains available under **Saved projects**.

If you imported a checkout from the managing computer, choose **Start locally** to use it instead. To open a different checkout or create a local repository, select **Open a local folder or checkout**.

New Boat checkouts inherit the catalog's saved project configuration. Reusing an existing checkout preserves its local project settings and actions. Changes to project configuration on different machines are not yet synchronized bidirectionally.

On clients without the project catalog:

1. On Sail Desktop's Welcome page, select an existing project from your supported agent history. Select **Review all** if you do not see it. Select **Start** to import the checked projects and available conversations. You can reopen the page from **Settings → About → Welcome page**.
2. For a project that Sail has not found, select **Add project** from the empty workspace or command palette. Choose the machine where you want the checkout. Select **Local folder** to open an existing directory on that machine, **Git URL** or a Git host repository to clone, or **New project** to create a repository. Confirm the folder or clone destination.
3. Check that the project appears in your project list. A private clone that fails with an authentication error needs repository access on the target machine, not another copy of your coding provider's API key.

To move a local thread to a managed Boat, choose **Move to Boat** from the thread menu. Sail can clone the missing checkout and record the source project association automatically. If you want to prepare a checkout before starting or moving a thread, open **Boats**, select the machine, and use **Add a project…** under **Projects**. You do not need to use that machine-level action before moving a thread.

On older Fly-only clients without the project catalog, connect a Boat first and add the project on that environment. See the credential setup below for the difference between a direct clone and a managed project clone.

## Set up project environment variables

Decide which settings the project expects. Check its README, `.env.example`, and setup commands. Use the variable names the application expects, for example `DATABASE_URL` or `EXAMPLE_API_TOKEN`.

- For non-secret configuration, commit defaults, an example environment file, and repeatable setup commands to the repository where appropriate. Provider environment settings under **Settings → Providers** are for the coding agent's own configuration, not your project's application configuration.
- For project secrets that must be available to agents and terminals on multiple machines, use project credentials backed by 1Password. You do not need to put the secret values in `.env` files.
- For tools that require an actual environment file, you can copy ignored files when adding a project to another machine. Sail selects small ignored `.env`, `.env.*`, `.envrc`, and `.dev.vars` files by default. The general **Add to another machine** dialog lets you review which files to copy. These copies are a snapshot of the source files, not continuous file sync. Your application's dotenv loader or setup command still needs to read the file. Only copy secrets to machines you trust. Do not commit the files containing secrets.

### Connect 1Password

1. In 1Password, create a Service Account under **Developer → Service Accounts**. Grant access only to the vaults that Sail needs. Grant write access if you also want Sail to create credentials in those vaults.
2. Copy the service account token, which starts with `ops_`. On Sail Desktop, ensure that the `op` CLI is installed on the managing computer. The personal Sail server image already includes it.
3. Open **Settings → Secrets**. Select **All projects** and the managing environment in the settings filter. Select **Add provider**, choose **Service account**, and paste the token into the private token field. Save the provider.

Sail stores the token in its private secret store and syncs the service account between paired Desktop and personal Web servers. A **Local CLI account** uses your existing `op` sign-in on one machine only. It does not provide that cross-host sync. See [Secrets](secrets.md) for more on secret providers and references.

### Authorize credentials for the project

1. Open the project's **Project settings** to find **Project credentials**. On clients without the catalog, select the project and managing environment in **Settings → Secrets**.
2. Select **Link existing reference** to authorize a field already in 1Password. Copy its secret reference from 1Password, such as `op://Development/MyApp/database-url`. Alternatively, select **Save new to 1Password** and enter the vault and value in Sail's private form.
3. Give the credential a descriptive name. Enter the exact **Environment variable** expected by your code, such as `DATABASE_URL`, and leave **Auto-use** enabled. Select **Save credential** or **Save to 1Password**. Repeat for each variable. Leave the variable name empty if the credential is only meant to answer matching secret requests.
4. Start a fresh agent session or open a new integrated terminal in the project. Sail supplies the authorized variables to those processes. A process that is already running may still have its old environment.

For a Boat checkout prepared from the managing server's catalog or associated with a managing-host project, Sail sends the project's authorized credentials to the Boat when it is prepared, when it wakes, and when its credentials change. In the project-scoped **Settings → Secrets** on the Boat, look for **Synced from managing host**. Sail sends the authorized values, not your Service Account token or other projects' credentials.

If you cloned directly on a Boat, the managing host may not have the source-project association needed for this sync. Check for **Synced from managing host** rather than assuming credentials arrived. For ongoing manager-side sync, use a Boat checkout associated with the managing host's project. To set up a standalone Boat checkout, select that Boat as the environment and follow the same secret-provider and project-credential steps if Secrets is available there. Install `op` on the Boat if necessary, and use a dedicated Service Account limited to that project's vault. Alternatively, supply individual credentials privately for the current task. Do not copy your main 1Password Service Account token onto a Boat just to make it work.

When an agent needs another credential, it can use a private secret request card. Where offered, **Also save in 1Password for this project** authorizes it for future sessions. To stop automatic access, disable **Auto-use** or remove the project credential. Existing processes may still hold previously supplied values.

### Verify environment variables without printing secrets

Open a new integrated terminal in the project on the intended machine. For a POSIX shell, check a required variable like this:

```sh
if [ -n "${DATABASE_URL:-}" ]; then
  echo 'DATABASE_URL is set'
else
  echo 'DATABASE_URL is missing'
fi
```

Replace `DATABASE_URL` with the actual variable name. Never print the value or dump the entire environment. If a variable is missing, check the project and environment selection, credential reference, **Auto-use**, and, on a Boat, the source-project association and sync status. Open a new terminal after correcting the setup.

## Make setup repeatable

You can start your first thread and ask the agent to inspect the project and follow its existing setup instructions. Sail does not copy installed dependencies or uncommitted code as part of a Git clone.

If you want to reuse a command, open **Settings → Projects → Actions → Add action**. Give it a name, such as **Install dependencies**, and enter the command your project uses, such as `npm ci`. Enable **Run automatically on worktree creation** if you want it to run in new worktrees. Enable **Wait for it to finish before the agent starts** if the agent needs the dependencies first. You can also save actions for running tests or starting a development server.

No configuration file is required. If your repository already contains project actions in `t3.json`, use **Import from t3.json** to add them. Keeping shared actions in the repository is optional; ask your agent to maintain that file if your team wants it. Keep secret values in project credentials rather than in actions or configuration files.

## Start your first thread

1. Create a new thread. Select your project, its intended machine, and a ready coding agent and model.
2. Choose the existing checkout for changes you want in that directory, or a worktree for isolated changes. See [Project settings](project-settings.md) and [Worktrees for projects with several repositories](multi-repo-projects.md#worktree-threads).
3. Ask the agent to inspect the project, verify that it can run its existing tests, and tell you what it found. Open the integrated terminal and diff to inspect the work.
4. To continue on another device, [connect that device to the same Sail environment](remote-access.md). If a managed Boat sleeps, wake it from **Boats** before opening its thread. Push commits to your Git remote when you want the changes available from another checkout.

## Keep working in Sail

- Use the [integrated terminal](terminal.md) to run shell commands on the thread's machine.
- Review changes and open pull requests with [source control](source-control.md).
- Choose how much autonomy an agent has with [permission modes](permission-modes.md).
- Connect a phone or browser and access remote development servers with [remote access](remote-access.md).
- Set up recurring jobs with [scheduled tasks](project-settings.md#scheduled-tasks-on-mobile) or durable multi-step [workflows](workflows.md).
