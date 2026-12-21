# DataGrip에서 Redis 연결 가져오기

[English](REDIS.md) · [Aurora MySQL과 AWS SSO](MAC-DATAGRIP.ko.md) · [설정용 CLI](CLI.md)

AmberBeak 0.3.0부터 일반 Redis와 **클러스터 모드가 꺼진 ElastiCache의 단일 엔드포인트**를 사용할 수 있습니다. 이 절차는 연결 설정만 옮깁니다. 키, 값, 비밀번호, 터널 설정과 세션은 복사하지 않습니다.

## 다른 Mac에서 Codex나 Claude Code에 맡기기

```text
https://github.com/chainofdive/AmberBeak 의 docs/REDIS.ko.md와 설치 스크립트를 읽어 줘.
기존 앱과 소스 수정 여부를 확인해. 로컬 변경을 보존하고, 필요하면 별도 폴더에서 최신 main을 받아 줘.
Apple Silicon과 macOS 12 이상인지 확인하고 --release로 설치해 줘. 기존 소스 설치본을 바꿀 때는 --replace를 추가해 줘.
이 Mac은 Aurora MySQL 8 IAM도 쓰므로 --with-rds-ca를 포함해. 설치 버전과 커밋을 알려 줘.
기존 Aurora 연결은 유지해. 설정을 다시 가져오거나 쓰기 권한, 환경 태그를 일괄 변경하지 마.
DataGrip 위치를 찾아 --redis --redact --dry-run --json으로 Redis만 미리 봐 줘.
비밀번호나 원본 XML을 출력하지 말고 TLS, redis_auth_hint, 차단·누락 사유와 읽기 전용 여부만 요약해 줘.
내가 고른 연결만 다시 미리 보고 같은 fingerprint로 --apply --expect를 써 줘.
접속, 키 열람과 변경은 하지 마. 비밀번호는 내가 앱에서 직접 입력할게.
```

## 설치된 앱과 연결 유지하기

1. 기존 AmberBeak에서 열어 둔 작업을 저장하고 앱을 종료합니다.
2. 로컬 수정이 없는 AmberBeak의 `main` 체크아웃에서 아래 명령을 실행합니다. 설치기는 기존 앱을 `~/Applications/AmberBeak-before-*.zip`에 보관합니다. 소스가 없거나 수정 중이면 [새 Mac 설치 안내](MAC-DATAGRIP.ko.md)를 참고해 별도 폴더에 복제합니다.
3. Aurora도 쓴다면 `--with-rds-ca`를 유지하세요. 이 옵션으로 받은 RDS용 CA는 Redis에 자동 적용되지 않습니다.

```sh
git pull --ff-only
./scripts/install-macos.sh --release --replace --with-rds-ca
AB="$HOME/.local/bin/amberbeak"
"$AB" --version
"$AB" sources datagrip --json
```

기존 연결의 환경이나 권한은 [저장된 연결 수정 방법](MAC-DATAGRIP.ko.md#이미-020에서-옮긴-경우)으로 따로 정리할 수 있습니다. 기존 `testing`에는 실제 테스트용 연결과 이전 버전의 개발용 연결이 섞일 수 있어 자동 변환하지 않습니다.

**0.3.1부터는 환경과 쓰기 권한을 고친 뒤에도 프로젝트 전체를 다시 미리 볼 수 있습니다.** 예를 들어 저장한 Redis 연결의 환경을 `development`로 바꾸면 다음 미리보기에는 `state: existing`과 저장된 환경, 읽기 전용 여부가 표시됩니다. 적용하면 새 연결만 추가됩니다. 기존 항목을 지우거나 `--only`로 제외할 필요가 없습니다. 같은 이름의 호스트, 포트, DB 번호, ACL 사용자명, TLS나 CA 경로가 달라졌다면 충돌 사유를 먼저 확인하세요.

## Redis만 미리보기

`PROJECT`를 선택한 프로젝트 폴더 또는 `dataSources.xml` 경로로 바꿉니다. [DataGrip의 Redis 설정](https://www.jetbrains.com/help/datagrip/redis.html)에서 호스트, 포트, TLS와 DB 번호를 비교하세요. CLI는 `jdbc:redis://`, `jdbc:rediss://`, `redis://`, `rediss://` 형식과 로컬 설정의 사용자명을 읽습니다. 기본 포트는 6379, 기본 DB는 0입니다.

```sh
PROJECT="/path/to/DataGrip/project"
"$AB" import datagrip --from "$PROJECT" --redis --redact --dry-run --json
```

`--redact`는 주소와 사용자명 등을 가리지만 **연결 이름은 남을 수 있습니다**. 결과를 외부에 통째로 붙여 넣지 마세요. `filtered`는 선택에서 제외한 연결, `skipped`는 해석하지 못한 원본입니다. `blocked`와 `conflict`가 있으면 선택한 묶음은 저장되지 않습니다.

| 미리보기 | 앱에서 확인할 사항 |
|---|---|
| `redis_auth_hint = acl-user` | 사용자명이 있습니다. ACL 사용자명과 해당 비밀번호를 확인합니다. |
| `redis_auth_hint = password-or-anonymous` | 사용자명이 없습니다. 암호가 필요하면 비밀번호만 입력합니다. 인증이 없는 서버에서만 둘 다 비웁니다. |
| `tls = verifyidentity` | **Verify host**로 서버 이름과 인증서를 검증합니다. 사설 CA가 필요하면 Redis용 PEM 파일을 `--ca`로 지정합니다. |
| `tls = disable` | 암호화되지 않은 연결입니다. 서버가 TLS를 요구하거나 신뢰할 수 없는 네트워크라면 접속 전에 **Verify host**로 바꿉니다. |
| `review-required` 또는 IAM, Cluster, Sentinel, SSH 표시 | 이 버전에서는 해당 구성을 직접 열 수 없습니다. 설정을 임의로 낮추지 말고 운영 담당자에게 접속 방법을 확인하세요. |

인증 힌트는 **원본에 사용자명이 있는지**만 나타냅니다. `redis://항목@호스트`처럼 사용자명과 암호가 구분되지 않는 주소는 건너뜁니다. 이 경우 앱에서 연결을 직접 추가하세요. 서버가 요구하는 인증은 추정할 수 없습니다. [ElastiCache IAM](https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/auth-iam.html)은 별도 토큰이 필요하며 현재 지원하지 않습니다. Redis에는 `--iam-profile`과 `--aurora-mysql`을 함께 쓰지 마세요. ElastiCache에 쓸 때는 [Primary와 Reader의 구분](https://docs.aws.amazon.com/AmazonElastiCache/latest/dg/Endpoints.html)을 확인하세요. 쓰기는 Primary에서만 시도합니다.

## 선택한 연결 저장하기

앱에서 **Import from DataGrip → Redis only**를 선택해도 됩니다. 처음에는 읽기 전용입니다. 쓰기가 필요한 행에 한해 **Read only**를 눌러 변경합니다. CLI 예시는 zsh와 bash에서 실행할 수 있습니다.

```sh
SELECTED=(import datagrip --from "$PROJECT" --redis --only "Cache" --redact)
"$AB" "${SELECTED[@]}" --dry-run --json
```

선택이나 옵션을 바꾸면 다시 미리 봅니다. 이름이 가려졌으면 `--only "Cache"`를 `--source-id ID --name "Cache"`로 대체합니다. 쓰기 가능하게 가져올 때만 `--writable`을 추가하세요. 여러 개를 한 번에 가져올 때는 쓰기용 원본 이름에만 `--writable-for "Cache Maintenance"`를 사용합니다.

```sh
"$AB" "${SELECTED[@]}" --apply --expect "선택한_미리보기의_64자리_fingerprint" --json
"$AB" doctor "Cache" --json
```

`doctor`는 기본적으로 오프라인 설정 검사입니다. 암호가 필요하면 앱에서 연결의 **Edit**을 열어 입력한 후 **Test**를 실행합니다. 실제 접속이 허용된 경우에만 `"$AB" doctor "Cache" --connect --json`으로 로그인과 PING을 확인하세요. `--no-keychain`은 키체인에서 암호를 읽지 않습니다. PING 성공만으로 탐색과 쓰기 권한까지 확인되지는 않습니다.

## 키 탐색과 변경

- **⌘F** 또는 **Ctrl+F**로 검색창에 이동합니다. 정확한 이름은 해당 키만 조회합니다. `session:*` 같은 패턴은 [SCAN](https://redis.io/docs/latest/commands/scan/)으로 검색합니다. 빈 페이지라도 **Next**가 켜져 있으면 남은 범위가 있습니다. 목록 수와 TTL은 마지막 조회 기준입니다.
- **Refresh**로 선택한 키를 다시 읽습니다. 문자열은 **Edit**, 해시와 리스트는 각 항목의 **Edit**을 사용합니다. 집합은 멤버를 추가하거나 제거합니다. 정렬 집합은 점수도 수정할 수 있습니다. 스트림 항목은 조회만 지원합니다.
- **+ String**으로 기존 키를 덮어쓰지 않고 문자열을 추가합니다. 문자열 수정은 원래 만료 시간을 유지합니다. **Set TTL**에는 양의 정수 초를 입력합니다. **Remove TTL**은 만료만 해제하고 **Delete key…**는 값 전체를 삭제합니다.
- 변경 전 연결 이름, 호스트, DB 번호와 키를 검토하고 확인 버튼을 누릅니다. [WATCH](https://redis.io/docs/latest/develop/using-commands/transactions/) 이후 다른 클라이언트가 키를 변경하면 자동으로 덮어쓰지 않습니다. 초안을 복사하고 취소한 뒤 다시 읽으세요. 응답을 받지 못했다면 저장 여부를 먼저 확인합니다.
- 문자열 미리보기와 각 편집 필드는 최대 64 KiB입니다. 바이너리는 16진수로 표시하고 잘린 값의 편집을 막습니다. 컬렉션은 서버가 한 번에 큰 값을 보낼 수 있어 실제 네트워크 사용량은 이 한도보다 클 수 있습니다.
- Redis 키와 값은 SQL 기록, 세션 복원, CLI와 MCP에 포함하지 않습니다. **Copy**는 클립보드에 값을 남깁니다. 읽기 전용은 서버의 ACL로도 제한하세요.
