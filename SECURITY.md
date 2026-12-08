# Security Policy / 보안 정책

## Credential Storage / 자격 증명 저장
- When `save_password = true` is enabled on a connection profile, RDBClient stores connection details in `connections.toml` under your OS user config directory with `0600` permissions on Unix (`-rw-------`).
- For shared machines or high-security environments, set `Save Password` to `No` (`save_password = false`) or use SSH key-based authentication (`ssh -N -L`) with `ssh-agent`.
- `connections.toml` is stored locally on your machine and is never transmitted externally except to the configured database or SSH host.

- 연결 프로필에서 `비밀번호 저장`을 켜면 OS 사용자 설정 디렉터리의 `connections.toml`에 저장되며, Unix 계열에서는 소유자만 읽고 쓸 수 있도록 `0600` 권한으로 보호됩니다.
- 공용 환경이나 보안이 중요한 운영 DB에서는 `비밀번호 저장`을 끄거나(`save_password = false`) `ssh-agent` 기반 SSH 키 인증을 사용하는 것을 권장합니다.

## Reporting a Vulnerability / 취약점 제보
If you discover a security vulnerability, please do **not** open a public issue with exploit details. Instead, report it privately via GitHub Security Advisories (`Security` → `Report a vulnerability`) or contact the repository maintainer directly.

보안 취약점을 발견한 경우 공개 이슈에 상세 내용을 바로 올리지 마시고, GitHub Security Advisories(`Security` → `Report a vulnerability`)를 통해 비공개로 제보해 주세요.
