# Security policy

## Supported versions

Security fixes go into the latest release only. Update to the newest version from
[Releases](https://github.com/crazymesut/yaziver/releases/latest) before reporting.

## Reporting a vulnerability

Please do **not** open a public issue for a vulnerability.

Use GitHub's private reporting instead: **Security → Report a vulnerability** on
[the repository](https://github.com/crazymesut/yaziver/security/advisories/new).

Include:

- the YaziVer version (`yaziver --version`) and operating system,
- what an attacker needs (a web page the user visits, a site already added, local access, …),
- steps or a proof of concept, and what happens versus what should happen.

You will get an answer within 7 days. Once a fix is released, the advisory is published and
you are credited unless you prefer not to be.

## Scope

In scope: the `yaziver` program, the JavaScript client (`assets/yaziver.js`), the release
workflow and the examples in `examples/` (an example that leads integrators into an insecure
setup is a bug).

Out of scope:

- anything that needs the attacker to already run code as the same user on the computer
  (they can edit `config.toml` directly),
- a site the user added being able to print to the printers it was allowed to use,
- printers that accept jobs from anyone on the network (raw TCP port 9100 has no
  authentication; that is the printer's design, not YaziVer's),
- the missing paid code-signing certificate (see [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)).

How YaziVer is meant to be secure, and its known limits, are described in
[docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md).
