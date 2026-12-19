# Local control CLI

Start RDP Quick and run `rdp-quick-cli --help`. Successful commands print JSON. Get options for an operation with `rdp-quick-cli connection edit --help` or the help for its subcommand.

```powershell
rdp-quick-cli group add "Work"
rdp-quick-cli group list
rdp-quick-cli group rename "Work" "Servers"
rdp-quick-cli connection add "Office" desktop.example.com --group "Servers" --user operator
rdp-quick-cli connection list --group "Servers"
rdp-quick-cli connection show "Office"
rdp-quick-cli connection edit "Office" --width 1920 --height 1080 --color-depth 16 --ssh-port 2222
rdp-quick-cli connection move "Office" --ungrouped
rdp-quick-cli connection default "Office"
rdp-quick-cli connect
rdp-quick-cli connect "Office" --via mstsc
rdp-quick-cli connect "Office" --via ssh
rdp-quick-cli connection delete "Office"
rdp-quick-cli group delete "Servers"
```

Use a name or ID to select a saved item. Use the ID if multiple connections share a name. Group deletion moves its connections to Ungrouped. `connection default --clear` clears the default. A successful RDP launch request means the app accepted the request. The remote server handles the login.

Use `--password-stdin` or `--ssh-password-stdin` to save a credential from a pipe. Use `--clear-password` or `--clear-ssh-password` to remove it. Windows Credential Manager stores secrets. The connection commands return configuration metadata.

The server and CLI use the application's local data directory and a private
current-user AF_UNIX socket. The server uses a fixed four-byte big-endian length
followed by JSON, with bounded message sizes and I/O deadlines.
`RDP_QUICK_STATE_DIR` overrides the app data directory for isolated
testing; set it to an existing, private temporary directory in both processes.
This override affects the CLI; test callers pass the same directory to `start`.
