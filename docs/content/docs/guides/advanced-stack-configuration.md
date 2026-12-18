---
title: "Advanced Stack configuration"
description: "Use Compose interpolation, a private environment file, and a mounted HTML file to configure one Nginx Stack. Change a binding and verify the result."
---

Deploy a page that shows **Citadel Files Test** and **Log level: debug**. Then
change one variable in Citadel and watch both the page and the container
environment change to `info` after redeployment.

Use an [online Docker Standalone Platform](/getting-started/first-platform)
with [support for attached files](/resources/stacks/web-editor#attach-project-files)
and port `18085` available. If the host has no local images yet, run
[your first Compose Stack](/getting-started/first-stack) to pull `nginx:alpine`.
Citadel needs a local image to prepare mounted files.

| File | Who reads it | What it supplies |
| --- | --- | --- |
| `compose.yml` | Docker Compose | The service, port, environment and file mount |
| `.env` | Compose during interpolation | The value of `${DEMO_STAGE}` |
| `app.env` | The `web` service through `env_file` | Environment variables and a demo password |
| `index.html` | Nginx | The page visitors see |

## 1. Create the Stack

Open **Stacks → Add Stack**, name it `stack-files-test`, select your Platform,
and choose **Web Editor**. Under **Files**, replace the contents of `compose.yml`.

```yaml
services:
  web:
    image: nginx:alpine
    ports:
      - "127.0.0.1:18085:80"
    env_file:
      - ./app.env
    environment:
      APP_ENV: ${DEMO_STAGE}
    volumes:
      - ./index.html:/usr/share/nginx/html/index.html:ro
```

Only the Docker host can reach the published port. The `:ro` suffix makes the
page read-only inside the container. A missing `DEMO_STAGE` warning is expected
until you add the next file.

## 2. Add the two environment files

Choose **Add file → Environment file** for each file. The **Compose interpolation**
switch determines whether the file supplies values to `compose.yml`.

### `.env`

Turn on **Compose interpolation** for this file.

```dotenv
DEMO_STAGE=staging
```

![The .env tab with DEMO_STAGE set to staging and Compose interpolation on](../../../public/screenshots/stack-tutorial-stage.png)
![The .env tab with DEMO_STAGE set to staging and Compose interpolation on](../../../public/screenshots/stack-tutorial-stage-dark.png)

### `app.env`

Leave **Compose interpolation** off. Only `web` needs these entries.
You'll link the two placeholders after saving the Stack.

```dotenv
APP_NAME=Citadel
APP_ENV=development
LOG_LEVEL=${DEMO_LOG_LEVEL}
DB_PASSWORD=${DEMO_PASSWORD}
```

Why set `APP_ENV` twice? The explicit `environment` entry in Compose takes
precedence over `env_file`. You'll verify that the container gets `staging`
even though `app.env` says `development`.

## 3. Add the page Nginx will serve

Choose **Add file → Configuration file** and name it `index.html`.
Anyone who can read the Stack can read this template, and Nginx serves the
rendered page to visitors. Use only public values here.

```html
<!doctype html>
<html lang="en">
  <meta charset="utf-8">
  <meta name="color-scheme" content="light dark">
  <title>${DEMO_TITLE}</title>
  <body style="font: 16px system-ui; margin: 2rem">
    <h1>${DEMO_TITLE}</h1>
    <p>Log level: ${DEMO_LOG_LEVEL}</p>
    <p>Version: 1.0.0</p>
  </body>
</html>
```

Return to `compose.yml`. Under **Variable references**, check that `DEMO_STAGE`
comes from `.env`. If you see **Checked on deploy**, open `.env` and return to
`compose.yml`. Select **Docker Hub** under **Container Registry**, then **Save**.
Wait to deploy until you've linked the files.

![Compose editor with all four files and .env as the source for DEMO_STAGE](../../../public/screenshots/stack-tutorial-compose.png)
![Compose editor with all four files and .env as the source for DEMO_STAGE](../../../public/screenshots/stack-tutorial-compose-dark.png)

## 4. Create the Stack bindings

In **Bindings**, choose **Add Binding → Add variable** twice.

| Name | Value |
| --- | --- |
| `DEMO_TITLE` | `Citadel Files Test` |
| `DEMO_LOG_LEVEL` | `debug` |

For the password, use a throwaway value. Nginx doesn't need a database.
This entry lets you verify secret delivery without displaying its value.

1. Choose **Add Binding → Create stored secret**. Name it `stack-files-password` and supply a dummy value.
2. Choose **Add Binding → Add secret key**. Enter `DEMO_PASSWORD`, select `stack-files-password`, and choose **Environment variable** delivery.

![Two Stack variables and the masked DEMO_PASSWORD secret key pointing to stack-files-password](../../../public/screenshots/stack-tutorial-bindings.png)
![Two Stack variables and the masked DEMO_PASSWORD secret key pointing to stack-files-password](../../../public/screenshots/stack-tutorial-bindings-dark.png)

## 5. Link the placeholders

Return to **Config → Files**. Citadel recognizes matching names, but you decide
which placeholders in attached files Citadel should replace.

Open `app.env`. Under **Variable references**, check that `DEMO_LOG_LEVEL` maps
to `LOG_LEVEL` and `DEMO_PASSWORD` maps to `DB_PASSWORD`. Choose **Link all (2)**.

![The app.env editor with Compose interpolation off and two matches ready to link to LOG_LEVEL and DB_PASSWORD](../../../public/screenshots/stack-tutorial-env.png)
![The app.env editor with Compose interpolation off and two matches ready to link to LOG_LEVEL and DB_PASSWORD](../../../public/screenshots/stack-tutorial-env-dark.png)

Open `index.html` and choose **Link all (2)** again. The two occurrences of
`DEMO_TITLE` share one link. Check for **Linked to Citadel**, then **Save**.

![The linked HTML template showing two references to DEMO_TITLE and one to DEMO_LOG_LEVEL](../../../public/screenshots/stack-tutorial-html.png)
![The linked HTML template showing two references to DEMO_TITLE and one to DEMO_LOG_LEVEL](../../../public/screenshots/stack-tutorial-html-dark.png)

## 6. Deploy and verify

Select **Deploy**, enter `stack-files-test` to confirm, and wait for `web`
to be running under **Services**. Open [the test page](http://127.0.0.1:18085)
on the Docker host. On a remote host, run `curl http://127.0.0.1:18085` in a
shell on that host.

![The Nginx page showing Citadel Files Test, log level debug and version 1.0.0](../../../public/screenshots/stack-tutorial-result.png)
![The Nginx page showing Citadel Files Test, log level debug and version 1.0.0](../../../public/screenshots/stack-tutorial-result-dark.png)

In **Services**, change **Logs** to **Terminal**. Choose the `web` container
and change the shell from `bash` to `sh` for Alpine.

![Services showing the web container on port 18085 and the Terminal ready to connect with sh](../../../public/screenshots/stack-tutorial-terminal.png)
![Services showing the web container on port 18085 and the Terminal ready to connect with sh](../../../public/screenshots/stack-tutorial-terminal-dark.png)

Select **Connect** and run these commands inside the container.

```sh
printenv APP_NAME APP_ENV LOG_LEVEL
test -n "$DB_PASSWORD" && echo "Secret received"
```

You should see these four lines. The last line confirms the password is set
without printing it.

```text
Citadel
staging
debug
Secret received
```

## 7. Update both files with one binding

In **Bindings**, edit `DEMO_LOG_LEVEL` and save `info` in place of `debug`.
Refresh the page served by Nginx. It still shows **debug** because the running
container is using the previous configuration.

![The Stack header with Redeployment required and the Redeploy button highlighted after a binding change](../../../public/screenshots/stack-tutorial-redeploy.png)
![The Stack header with Redeployment required and the Redeploy button highlighted after a binding change](../../../public/screenshots/stack-tutorial-redeploy-dark.png)

Select **Redeploy** in the Stack header and confirm. When the operation
finishes, refresh the page and reconnect the terminal. The page should show
**Log level: info** and `printenv LOG_LEVEL` should return `info`. The reminder
clears after the full Stack deploys successfully.

When you're finished, **Stop** the Stack to free the port.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| `DEMO_STAGE` is missing | Turn on **Compose interpolation** for `.env`. A binding named `DEMO_STAGE` takes precedence over that file. |
| The page displays `${DEMO_TITLE}` | Link the variable in `index.html`, save and redeploy. Linking it in another file has no effect here. |
| **Link secret** is unavailable | Check that `app.env` is referenced through `env_file`, interpolation is off, and the secret uses environment-variable delivery. Configuration files accept variables only. |
| **Review bindings** appears | Check the key in **Bindings**. If you replaced its source, review the new source in **Files** before choosing **Confirm source**. |
| The browser can't connect | Open the URL on the Docker host. If you changed the port in `compose.yml`, use that port in the URL too. |

See [Web Editor Stacks](/resources/stacks/web-editor#attach-project-files) for
file requirements and [Variables and secrets](/guides/variables-and-secrets#how-references-resolve)
for more on binding precedence.
