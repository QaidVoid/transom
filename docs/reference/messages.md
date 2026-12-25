# Messages

Every program in a session can ask Transom what is there, follow every change, and do everything that a bind can do. The command `transom msg` does this from a terminal or a script. Other programs can use the socket directly.

## The command

```sh
transom msg windows
transom msg do 'focus(left)'
transom msg --window 12 do 'float(on)'
transom msg reload
```

| Command | What it does |
| --- | --- |
| `outputs`, `devices`, `workspaces`, `windows`, `panels`, `binds`, `counters`, `state` | Prints what is there. The configuration can use the names of outputs and devices as they are. |
| `events` | Prints the state, and then every change until the session ends |
| `pick` | Lets you click on a window and prints what `windows` says about it. Escape cancels it. |
| `do ACTION` | Does an [action](/reference/actions) as you would write it in a bind. When it is not possible, the command says why and ends with status 1. |
| `preview FILE` | Says which settings, binds and rules would change with the configuration in that file, and which open windows its rules would treat differently. It changes nothing. |
| `reload` | Reads the configuration again and says what is wrong with it. Transom also does this by itself when you save a file. |

`--window` names the window for an action by the number that `transom msg windows` prints. Without it, the action is about the focused window.

With `--json`, the answers are JSON with one value on each line. This prints the titles of all windows:

```sh
transom msg --json windows | jq -r '.[].title'
```

## The socket

The path of the socket is in the environment variable `TRANSOM_SOCKET`. Only the user of the session can open it. Every program that can open it can do everything that the user can do with a bind, which includes starting programs.

Each message is one JSON value on a line of its own. Transom begins with a greeting:

```json
{"transom":{"version":"0.0.0","protocol":1}}
```

### Versions

`protocol` grows when older programs could misunderstand the messages. New fields and new events can appear without that, so ignore those that you do not know.

### Requests and answers

A program sends one request on each line, such as `"windows"` or the following one:

```json
{"do":{"action":{"focus":{"step":"left"}},"window":null}}
```

Every request gets one line, in the order of the requests. It is either `{"answer":…}` or `{"error":"the reason"}`.

### Events

After the request `"events"`, lines with `{"event":…}` arrive as well. The first one contains the whole state, and the others say what changed. They arrive before the answer to the request that caused them. A program that reads slowly gets fewer events, which still lead to the present state.

Actions have the names and the fields that they have in the configuration. A name without fields is a text, such as `"close_window"`. Fields with a default can be left out.

### Limits

A request has at most 64 KiB, and 64 programs can be connected at once.
