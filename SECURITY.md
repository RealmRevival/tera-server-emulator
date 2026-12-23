# Security policy

This is a local/LAN emulator in alpha. Do not expose `tera-server`, `tera-portal` or their status ports to the internet: accounts have no passwords, so anybody who can reach the game port can play every character and use GM commands. Set `TERA_BIND_ADDRESS` to anything but a loopback address only for a trusted network or a VPN.

Report vulnerabilities privately through [GitHub security advisories](https://github.com/RealmRevival/tera-server-emulator/security/advisories/new), not as public issues. Include the affected version or commit, the component and the steps to reproduce. Expect a first answer within a week.

Only the latest release and `main` receive fixes.
