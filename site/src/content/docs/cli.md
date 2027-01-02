---
title: CLI
seoTitle: Command line reference for the server
description: 'Each subcommand of the turmite binary with its options, from serve and init to user, counters and healthcheck.'
---

Turmite is one binary, `turmite`, and the entrypoint of the Docker image. On an install made with `install.sh`, run commands as root in `/opt/turmite` through `docker compose`:

- In a running container, give the full command: `sudo docker compose exec api turmite version`.
- In a new container, give only the subcommand, because the entrypoint is `turmite`: `sudo docker compose run --rm api migrate`.

`turmite` with no command runs `turmite serve`. The logs are JSON lines when the output is not a terminal.

| Command | Does |
|---|---|
| `turmite serve` | Runs the server |
| `turmite init` | Writes `.env` and `secrets/` for a new install |
| `turmite migrate` | Runs the database migrations |
| `turmite setup-link` | Prints the link or the code that creates the root account |
| `turmite user reset2fa <email>` | Turns off two-factor for one user |
| `turmite user reset-password <email>` | Sets a new random password for one user |
| `turmite admin` | Reads one JSON request to list or set up shops and issue an encrypted API key |
| `turmite project <command>` | Makes a shop, brands its checkout and prints its API key |
| `turmite node <command>` | Lists the networks and nodes, or adds a node |
| `turmite wallet <command>` | Lists or sets the wallets of a project |
| `turmite hot-wallet <command>` | Lists the hot wallets, or makes one for a project |
| `turmite webhook list <ID>` | Prints the last webhooks of a project, and what the shop answered |
| `turmite check [<ID>]` | Shows the coins that each project accepts, and what it still needs |
| `turmite instructions` | Prints the [guide for coding agents](/docs/agents/) |
| `turmite counters raise --by <n>` | After a database restore, skips deposit address indexes |
| `turmite version` | Prints the version |
| `turmite healthcheck` | Checks that the local server answers |

`turmite --help` and `turmite <command> --help` print the options.

## turmite serve

```text
turmite serve [--role all|api|worker] [--demo]
```

| Option | Meaning |
|---|---|
| `--role all` | The default. Runs the API and the worker in one process. For small installs and local tests |
| `--role api` | Merchant API, checkout pages and dashboard. Holds no private key |
| `--role worker` | Chain watchers, confirmations, expiry, sweeps, payouts, webhook delivery, address pool refill, exchange swaps and update checks. Opens no port |
| `--demo` | Uses mock chains in place of real nodes. For a local trial only. See [Quick start](/docs/quick-start/) |

The `api` role listens on `TURMITE_LISTEN` (default `0.0.0.0:8080`). Only the `worker` role can decrypt hot keys and the deposit seed. The install script runs the two roles in separate containers, so the process that faces the internet holds no key.

Migrations run when `serve` starts. They are in the binary.

| Role | Reads |
|---|---|
| `api` | `TURMITE_DATABASE_URL`, `TURMITE_SITE_URL`, `TURMITE_SECRET`, `TURMITE_MODE`, `TURMITE_HOT_RECIPIENT`, `TURMITE_LISTEN`, `TURMITE_TRUSTED_PROXIES`, `TURMITE_SMTP_URL`, `TURMITE_SMTP_FROM` |
| `worker` | `TURMITE_DATABASE_URL`, `TURMITE_SITE_URL`, `TURMITE_SECRET`, `TURMITE_MODE`, `TURMITE_HOT_IDENTITY_FILE`, `TURMITE_HOT_PASSPHRASE` or `TURMITE_HOT_PASSPHRASE_FILE`, `TURMITE_SMTP_URL`, `TURMITE_SMTP_FROM` |
| `all` | The union of both |

Start-up checks:

- Every role refuses to start without `TURMITE_SECRET`, except with `--demo`.
- Every role refuses to start on mainnet with an `http://` site URL, and when `TURMITE_MODE` differs from the mode of the database.
- The `worker` and `all` roles refuse to start when `TURMITE_HOT_IDENTITY_FILE` is set and no passphrase is given, when the passphrase is wrong, or when the identity is not the one of the database.
- The `api` role can run without `TURMITE_HOT_RECIPIENT`. It then uses the public key that the worker published. Until the worker has started once, the dashboard cannot generate or import hot keys.
- The `worker` and `all` roles make the identity file on the first start of an install. When the file is missing later, they refuse to start.

With `--demo`, `TURMITE_SECRET` is optional, the mode is always `testnet`, and the `TURMITE_HOT_*` variables are not used. See [Environment variables](/docs/environment/).

Examples:

```bash
# One process, for a local test
turmite serve

# Two processes, as the install script runs them
turmite serve --role api
turmite serve --role worker

# Mock chains on your computer
turmite serve --demo
```

Run one `worker` per install. Two workers process the same payments at the same time. You can run more than one `api` process. Each `api` process counts rate limits and wrong two-factor codes on its own.

## turmite init

Writes the configuration for a new install: `.env` and the `secrets/` directory. The install script runs it for you.

```text
turmite init --site-url URL [--mode testnet|mainnet] [--dir DIR] [--no-store-passphrase] [--owner UID:GID] [--force]
```

| Option | Meaning |
|---|---|
| `--site-url` | Required. The public URL, for example `https://pay.example.com`. Mainnet needs `https://` |
| `--mode` | `testnet` (the default) or `mainnet`. The install script uses `mainnet` by default |
| `--dir` | The directory with `docker-compose.yml`. The default is the current directory. In the image it is `/data` |
| `--no-store-passphrase` | Do not write the passphrase to disk. You then give `TURMITE_HOT_PASSPHRASE` at start |
| `--owner` | When `init` runs as root, give `secrets/` and its files to this user and group. The default is `65532:65532`, the user of the image |
| `--force` | Replace an existing `.env` and identity. The old hot keys then become unreadable |

It does these steps:

1. It asks for a hot-wallet passphrase of at least 12 characters, two times. It uses `TURMITE_HOT_PASSPHRASE` instead when that variable is set. Without a terminal and without the variable, it stops.
2. It makes an age identity, encrypts it with the passphrase and writes it to `secrets/hot-identity.age`.
3. It writes the passphrase to `secrets/hot_passphrase`, so the worker can restart without you. `--no-store-passphrase` skips this step.
4. It sets mode `700` on `secrets/`. As root, it gives `secrets/` to the `--owner` user.
5. It writes `.env` with the version, the mode, the site URL, a random `TURMITE_SECRET`, the public key of the identity as `TURMITE_HOT_RECIPIENT`, the file paths for the worker, a random database password, `TURMITE_DATABASE_URL` and the Caddy site address.

The files get mode `600`. `turmite init` refuses to overwrite an existing `.env` or identity without `--force`. Keep a copy of `.env` and `secrets/` offline. See [Backups and restore](/docs/backups/).

To run it from the image:

```bash
sudo docker run --rm -it --user 0:0 -v /opt/turmite:/data turmitehq/turmite:0.9.0 \
  init --mode mainnet --site-url https://pay.example.com
```

## turmite migrate

Runs the database migrations, prints `migrations applied` and exits. Needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`.

`turmite serve` runs the migrations at start, so you do not need this command in normal use. Use it to migrate before you start a new version:

```bash
cd /opt/turmite
sudo docker compose run --rm api migrate
```

Take a database dump first. See [Upgrades](/docs/upgrades/).

## turmite setup-link

Prints the link that creates the first account, for example `https://pay.example.com/dashboard/setup?code=...`. The link holds the value of `TURMITE_SETUP_CODE`, or a code that comes from `TURMITE_SECRET`, so it is the same on each run. Anyone with the link can take the root account until the account exists. After that, the code does nothing and the command stops with an error. Needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`. Without a public address, the command prints only the code, and you enter it at the local address of the dashboard.

```bash
cd /opt/turmite
sudo docker compose exec api turmite setup-link
```

While no account exists, the `api` process also writes the link to its log at start: `no account yet: open https://... to create the first account`. Use the log when your hosting panel gives no shell. With `TURMITE_SETUP_CODE`, the log names the variable and not its value. Anyone who can read the log can take the root account until it exists.

## turmite user reset2fa

```text
turmite user reset2fa <email>
```

Turns off two-factor authentication for the user with this email. The user then signs in with the password and enrols again on the account page. Needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`.

```bash
cd /opt/turmite
sudo docker compose exec api turmite user reset2fa ops@example.com
```

The command also ends all sessions of the user and writes a `user.2fa_reset` entry to the audit log.

Use it when a user loses the authenticator. Check the identity of the person before you run it. Anyone who can run this command has shell access to the server. The root user can also reset two-factor for another user on the **Users** page.

## turmite user reset-password

```text
turmite user reset-password <email>
```

Sets a new random password for the user with this email and prints it. Use it when a user, or the root user, lost the password. Two-factor stays as it was. The command ends all sessions of the user and writes a `user.password_reset` entry to the audit log. The user changes the password on the account page after sign-in. Needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`.

```bash
cd /opt/turmite
sudo docker compose exec api turmite user reset-password ops@example.com
```

## turmite admin

Run the admin API through the server shell. It uses the database connection and the installation secret of the API container. It opens no port. A merchant API key gives no access to it.

Send one JSON object of at most 3 MB on standard input. Read one JSON object on standard output. An error gives a nonzero exit code and a response with `statusCode`, `code` and `message`.

```bash
printf '%s' '{"op":"project.list"}' | sudo docker compose exec -T api turmite admin
```

The `projects` array gives the ID, name, tickers and checkout domain of each shop.

For each change, generate a new UUID for `request_id`. Keep it for retries. Turmite saves the change and its audit entry in one transaction. A repeat returns the same IDs with `replayed: true`. Other data with the same ID gives error 409.

To copy the wallets, network switches and hot wallet assignments of project 1, send a request such as this one.

```json
{"op":"project.create","request_id":"828ebb53-c747-4a5b-92cf-9f62113a9be1","name":"Shop","wallets_from":1}
```

Use the returned `project_id` in the next request. The new shop has its own IPN secret and no API keys.

```json
{
  "op": "project.set",
  "request_id": "0ef80c21-cfd3-4589-8247-4c49f96f10b3",
  "project_id": 2,
  "support_email": "help@shop.example",
  "return_url": "https://shop.example/thanks",
  "theme": {"radius": 12, "credit": false}
}
```

You can also send `logo_base64` with the Base64 data of a PNG, JPEG or WebP file of at most 2 MB. Omit a setting to keep it. A [theme](/docs/checkout-theme/#copy-a-theme) replaces the full theme. The return URL must use an allowed host.

### Send a key to a secret store

Use the public key of the recipient from `age-keygen`. Keep the private key on the receiving machine.

```json
{"op":"api_key.create","request_id":"850fa923-24b7-4374-ba93-db066dc56b19","project_id":2,"recipient":"age1..."}
```

The first response includes `project_id`, `api_key_id` and `api_key_age_base64`. Decode the last field and pipe the decrypted key directly to your secret store. For example, with Bash, jq, age and Vault, put the request with the full public key in `request.json`.

```bash
set -eo pipefail
reply=$(sudo docker compose exec -T api turmite admin < request.json)
encrypted=$(printf '%s' "$reply" | jq -er '.api_key_age_base64')
printf '%s' "$encrypted" | base64 -d | age -d -i identity.txt | vault kv put secret/shop api_key=-
```

Turmite never saves the encrypted key. A retry returns the IDs only. If you lose the first response, revoke that key before you request another one.

### Read the IPN secret

To check webhook signatures, get the IPN secret of the same project. Use a new request ID and the full public key of the recipient.

```json
{"op":"project.ipn_secret","request_id":"6fb716ab-d99f-43e6-8f10-b65cd0a06314","project_id":2,"recipient":"age1..."}
```

Use `ipn_secret_age_base64` in the same pipe. Turmite records the read in the audit log. A retry returns only `project_id` and `replayed: true`. To read the secret again, use a new request ID. This operation does not change the secret.

## turmite project

Sets up shops without the dashboard. Each command needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`, asks for no two-factor code and writes to the audit log. Anyone who can run it has shell access to the server.

A command prints only its result, so you can pipe a key into the secret store of the shop. `list`, `create`, `api-key` and `ipn-secret` print JSON with `--json`.

| Command | Does |
|---|---|
| `turmite project list` | Prints the ID, the name, the tickers and the checkout domain of each project |
| `turmite project create <name> [--wallets-from <ID>]` | Makes a project and prints its ID. `--wallets-from` copies the wallets and the hot wallets of another project |
| `turmite project set <ID> [options]` | Changes the settings below. The others stay as they are |
| `turmite project theme <ID>` | Saves the [checkout theme](/docs/checkout-theme/#copy-a-theme). Reads the JSON from standard input |
| `turmite project logo <ID>` | Saves the logo. Reads a PNG, JPEG or WebP image from standard input |
| `turmite project api-key <ID> [--label <name>]` | Makes an API key and prints it. Turmite does not show it again |
| `turmite project ipn-secret <ID>` | Prints the IPN secret |

Options of `turmite project set`. An empty value, for example `--checkout-domain ""`, removes a setting that is not required.

| Option | Setting |
|---|---|
| `--name` | Project name, which is the store name on the checkout |
| `--checkout-domain` | Host name of the [checkout domain](/docs/projects/#give-a-project-a-checkout-domain) |
| `--message`, `--support-email`, `--support-url` | [Text and links](/docs/checkout/#text-and-links) on the checkout |
| `--return-url`, `--return-hosts` | Return URL and the allowed return hosts, separated by commas |
| `--signature-header` | Name of the [IPN signature header](/docs/webhooks/#headers) |
| `--payment-window`, `--invoice-window` | Time limits in minutes |

[Add a shop from the command line](/docs/projects/#add-a-shop-from-the-command-line) has the commands in order.

## turmite node

Each command needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`, asks no question and writes changes to the audit log. This also applies to `turmite wallet`, `turmite hot-wallet`, `turmite webhook` and `turmite check`. With `--json`, each prints JSON.

| Command | Does |
|---|---|
| `turmite node list` | Prints each network, whether it is connected, and its nodes with the last error |
| `turmite node add <network> <URL> [--label <name>]` | Saves a node and connects to it. The result tells if the node answers |

The network names are `bitcoin`, `monero`, `ethereum`, `base`, `polygon`, `bsc`, `tron`, `solana` and `ton`. [Node URLs](/docs/nodes/#node-urls) has the format for each one. With `-` in place of the URL, the command reads it from standard input, so a key in it does not stay in the shell history:

```bash
sudo docker compose exec -T api turmite node add ethereum - < node-url.txt
```

## turmite wallet

| Command | Does |
|---|---|
| `turmite wallet list <ID>` | Prints where each network of the project sends the money |
| `turmite wallet set <ID> evm --address <address>` | Sets the cold wallet for Ethereum, Base, Polygon and BNB Smart Chain |
| `turmite wallet set <ID> tron --address <address>` | Sets the address. The same for `solana` and `ton`. On TON, `--memo` adds a memo |
| `turmite wallet set <ID> bitcoin --xpub <key>` | Sets the account public key and prints the first receive addresses. Compare them with your wallet |
| `turmite wallet set <ID> monero --address <address> --view-key <key>` | Sets the view-only wallet. `--restore-height` gives the first block to scan. `--view-key -` reads the key from standard input |

The checks are those of the [Wallets page](/docs/wallets/).

## turmite hot-wallet

| Command | Does |
|---|---|
| `turmite hot-wallet list` | Prints the ID, the family and the address of each hot wallet |
| `turmite hot-wallet create <ID> <family> [--label <name>]` | Makes a key, assigns it to the project and prints the address to fund. The families are `evm`, `tron`, `solana` and `ton` |

The worker must have started one time before you make a [hot wallet](/docs/hot-wallets/).

## turmite webhook

`turmite webhook list <ID>` prints the last webhooks of a project, the newest first: the time, the status, the event, the URL, and the error or the HTTP status of the answer. `--limit` changes the number, which is 20. Use it to find out why a shop did not get a [webhook](/docs/webhooks/).

## turmite check

Prints the coins that each project accepts now. Below them, it lists what is still necessary, each with the command that does it. With a project ID, it shows only that project.

```text
$ turmite check
Turmite 0.9.0, testnet, https://pay.example.com

Project 1, My shop
Accepts: ethbase, usdcbase
- EVM deposits stay at their addresses until the project has a hot wallet for the fees.
    turmite hot-wallet create 1 evm
- The shop has no API key.
    turmite project api-key 1
```

## turmite instructions

Prints the [guide for coding agents](/docs/agents/) of the installed version. It needs no variables.

## turmite counters raise

```text
turmite counters raise --by <n>
```

Use it after you restore a database dump. It adds `n` to each deposit address counter (per network, per EVM family and per project wallet) and deletes the free addresses of the address pool. New payments then do not get the addresses that Turmite gave out after the dump. The worker makes new pool addresses. `n` is 1 to 1000000. Needs `TURMITE_DATABASE_URL` and `TURMITE_SECRET`.

Use an `n` larger than the number of payments made after the dump. On Bitcoin, the skipped addresses are a gap in your wallet: set the gap limit of your wallet above `n`. See [Backups and restore](/docs/backups/#after-a-restore).

The command writes a `counters.raise` entry to the audit log.

## turmite version

Prints `turmite` and the version, for example `turmite 0.9.0`, and exits.

```bash
sudo docker compose exec api turmite version
```

The dashboard shows the same version on the **Updates** page.

## turmite healthcheck

Sends `GET /healthz` to the server on `TURMITE_LISTEN`, through the loopback address. It exits with `0` when the answer is `200` and `ok`, and with `1` in other cases. The image has no `curl`, so its Docker `HEALTHCHECK` runs this command every 30 seconds.

```bash
sudo docker compose exec api turmite healthcheck
```

## Next

- [Configuration](/docs/environment/)
- [Backups and restore](/docs/backups/)
