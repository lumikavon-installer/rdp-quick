# Local control CLI

Run `rdp-quick-cli --help` for commands. Start RDP Quick before using the CLI.
The command prints a JSON value on success and a fixed error on failure.
The application must not return passwords or other credentials in command responses.

The server and CLI use the application's local data directory and a private
current-user AF_UNIX socket. The server uses a fixed four-byte big-endian length
followed by JSON, with bounded message sizes and I/O deadlines. No network port
is opened. `RDP_QUICK_STATE_DIR` overrides the app data directory for isolated
testing; set it to an existing, private temporary directory in both processes.
This override affects the CLI; test callers pass the same directory to `start`.
