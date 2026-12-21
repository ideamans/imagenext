# Security policy

## Reporting a vulnerability

Report it privately through GitHub: **Security → Report a vulnerability**
(<https://github.com/ideamans/imagenext/security/advisories/new>). Do not open a public issue.

Include the form (batch, PHP, watch, Apache module, nginx module, web server), the version (`version`, or the PHP
admin page), and how to reproduce it. An image that triggers the problem is welcome as an attachment.

We answer within five business days (Japan time), and publish a fixed release with an advisory: on GitHub, in
the release notes, and as a security update in the dnf repositories, so that `dnf upgrade --security` and
dnf-automatic install it. With your agreement, we credit you in the advisory.

## Supported versions

Only the latest release of each package receives fixes. Upgrades keep existing caches valid, and the packages can
update themselves with the operating system's automatic updates
(<https://www.imagenext.net/en/operations/upgrades#automatic-updates>).
