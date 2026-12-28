[English](cli.md) | [العربية](cli.ar.md)

# Command line

`kawaro` is the command line client of the hive: it talks to the same background service the file manager uses. `kawaro help <command>` prints the options of one command, and every command also accepts `--help`.

## Convert

| Command | What it does | Example |
| --- | --- | --- |
| `open` | Show the hive for files | `kawaro open photo.png` |
| `drop` | Show the hive waiting for a dragged file, for a shortcut pressed while dragging | `kawaro drop --hold` |
| `convert` | Convert files in this process, without the service | `kawaro convert --to webp photo.png` |
| `run` | Run one action by id | `kawaro run image.to-webp photo.png` |
| `actions` | List the actions that fit files, or print one action's options schema | `kawaro actions --json photo.png` |

## Jobs

| Command | What it does | Example |
| --- | --- | --- |
| `jobs` | List the jobs of this session with their outcome counts | `kawaro jobs` |
| `results` | Show what happened to one job, unit by unit | `kawaro results 3` |
| `retry` | Retry the failed units of a finished job as a new job | `kawaro retry 3` |
| `cancel` | Ask the queue to cancel one job | `kawaro cancel 3` |

## Service

| Command | What it does | Example |
| --- | --- | --- |
| `daemon` | Start the background service in the foreground | `kawaro daemon` |
| `ping` | Check that the service answers | `kawaro ping` |
| `reload` | Make the service re-read settings and action files | `kawaro reload` |
| `quit` | Stop the service | `kawaro quit` |

## Setup

| Command | What it does | Example |
| --- | --- | --- |
| `settings` | Open the settings window | `kawaro settings` |
| `doctor` | Report which engines and helper tools this system has | `kawaro doctor` |
| `integration` | Add or remove the Explorer right click menu (Windows) | `kawaro integration install` |
| `mcp` | Serve the Model Context Protocol for a local AI app, or print the host snippet | `kawaro mcp --snippet claude` |

## Updates

| Command | What it does | Example |
| --- | --- | --- |
| `update` | Check for an update, download and verify it, and install it | `kawaro update` |

Everything runs on your machine: no command sends a file anywhere.
