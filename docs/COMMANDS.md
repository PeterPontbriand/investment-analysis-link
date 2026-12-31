# Commands for applications

An application uses the link through the `ian-link` program. It adds `--json` and reads one line from standard output. The exit code is 0 for success and 1 for a failure.

The link's service (`ian-link serve`) must run for `share` and `open`.

## Offer a service

```text
ian-link share portfolio 50123 --json
ian-link unshare portfolio --json
```

The name holds 1 to 32 lower-case letters, digits and hyphens. A shared service stays shared until `unshare`. An application shares again at each start, so a changed port is correct.

```json
{"schema_version":1,"reply":"sharing","service":"portfolio","port":50123}
```

## Use a service of another computer

```text
ian-link open ollama --on Desk --json
ian-link close ollama --on Desk --json
```

```json
{"schema_version":1,"reply":"opened","address":"127.0.0.1:29340","host":"127.0.0.1:11434","reached":true}
```

- Connect to `address`.
- Send `host` as the `Host` header. Some applications accept only their own address there.
- Run `open` again at each start. `host` changes when the other application moves to another port.
- `reached` is `false` when the other computer does not answer. The address still exists.

## List

`ian-link list --json` gives `computers`, `shared` and `opened`. `ian-link check --json` also asks each computer whether it answers.

## Failures

```json
{"schema_version":1,"reply":"failed","reason":"not_shared","message":"No service with that name is shared."}
```

Act on `reason`. The text in `message` can change.

| `reason` | Meaning |
| :--- | :--- |
| `not_running` | The link's service does not run |
| `unknown_computer`, `ambiguous_name` | No paired computer, or more than one, has that name |
| `unreachable` | The computer does not answer, and the service was never opened |
| `not_shared` | The computer does not share that service |
| `not_open` | The service is not open here |
| `bad_name` | The name or the port cannot be used |
| `port_taken` | Another program uses the local address |
| `too_many` | The limit of 32 services is reached |
| `failed` | Another failure |

## Changes

A change that only adds fields or reasons keeps `schema_version`. An application ignores a field that it does not know.
