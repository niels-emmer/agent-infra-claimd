# Security

## Reporting

Report suspected vulnerabilities privately via GitHub's "Report a vulnerability" (Security → Advisories) rather than a public issue.

## Model

claimd is a **LAN-only** service, bearer-token protected, with no user accounts or personal data. The token is the only credential and grants full control of the lease store. Threat model: [docs/threat-models/claimd.md](docs/threat-models/claimd.md).

- Do not expose the service to the public internet.
- Never commit `.env` or tokens. Tokens in the repo are only ever test fixtures.
- Container: non-root uid 10001, read-only rootfs, `cap_drop: ALL`, `no-new-privileges`, own Docker network.
