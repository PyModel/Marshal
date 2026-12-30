# Installation

Run `marshal manage-install list` to see which hosts support automatic setup.
Use `marshal manage-install install --help` to select an agent, scope and mode.
Inspect the preview before adding `--apply`. Use the same scope for status,
update and uninstall. Remove the managed profile before switching to the compact
report profile with `marshal setup`.

For manual use, copy `skills/marshal` into the host's skills directory and
start a new session. Remove only that copy to undo the installation.
The hooks require their host's permission to run and an explicit always-on flag.
Use `marshal manage-install export` to print the instructions for other hosts.
