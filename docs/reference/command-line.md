# Command line

## `transom`

```sh
transom [OPTIONS] [-- PROGRAM [ARGUMENTS]]
```

Runs a session, and `PROGRAM` in it. From a terminal it uses the monitors of the machine, and otherwise a window of the present session.

| Option | What it does |
| --- | --- |
| `-c`, `--config FILE` | Reads the configuration from `FILE` |
| `--timeout SECONDS` | Ends the session after this time |
| `--headless` | Shows nothing, for tests and remote machines |
| `--panic SECONDS` | Crashes after this time, to see what that leaves behind |
| `-h`, `--help` | Prints the options |
| `-V`, `--version` | Prints the version |

| Variable | What it does |
| --- | --- |
| `TRANSOM_LOG` | How much goes into the log, such as `debug` |
| `TRANSOM_SOCKET` | Is set for programs in the session, see [Messages](/reference/messages#the-socket) |

## `transom check`

```sh
transom check [FILE]
```

Looks for mistakes in the configuration, or in another file. It ends with status 1 when there are some.

## `transom interface`

Prints what an editor needs to know about the settings. See [Help from your editor](/configuration/#help-from-your-editor).

## `transom msg`

Asks a running session for something, or does something in it. See [Messages](/reference/messages).
