<img src="packaging/icons/Lagoon.svg" alt="오리와 데이터베이스 아이콘" width="112">

# AmberBeak 데스크톱 클라이언트

PostgreSQL, MySQL, SQLite, 단일 서버 Redis를 다루는 무료 데스크톱 앱입니다. [dbui v0.6.0](https://github.com/JosueRhea/dbui/tree/878e60bef27403571b23301a9230be09a29e6d7e)을 기반으로 Rust와 GPUI를 사용합니다.

**개발 미리보기** · [English](README.md) · [검증 결과](docs/VALIDATION.md) · [MIT 라이선스](LICENSE)

별도 앱 계정이나 유료 등급이 없고 연결 수와 탭 수에 과금하지 않습니다. 처음에는 개발용 DB에서 접속과 저장을 확인하세요.

**[새 Mac에 설치하고 DataGrip 연결 가져오기](docs/MAC-DATAGRIP.ko.md)**에서 Aurora MySQL 8, AWS IAM과 SSO 설정 순서, Codex와 Claude Code에 붙여 넣을 요청문을 확인할 수 있습니다.

## Mac에 설치하기

**[GitHub Releases에서 받기](https://github.com/chainofdive/AmberBeak/releases/latest)** · Apple Silicon, macOS 12 이상

1. `AmberBeak-…-macos-arm64.zip`을 풀고 **AmberBeak.app**을 응용 프로그램 폴더로 옮깁니다. Rust 설치는 필요 없습니다.
2. 0.4.0 이하를 사용 중이면 작업을 저장하고 앱을 종료한 뒤 같은 위치의 앱을 한 번 교체합니다. 설치 스크립트를 썼다면 아래 `--release` 명령에 `--replace`를 추가하면 이전 앱을 백업하고 CLI 링크를 유지합니다.
3. 0.5.0 배포판부터 하루에 한 번 GitHub에서 새 버전을 확인하고 설치 전에 묻습니다. **AmberBeak → Check for Updates…**에서 직접 확인할 수 있습니다. [설정에서 자동 확인을 끄는 방법](docs/SETTINGS.ko.md#다른-mac에서-업데이트)도 참고하세요.

## 소스에서 실행하기

Xcode 명령줄 도구, **Rust와 Cargo 1.94.0 이상**, Python 3.9 이상을 준비합니다. 개발에는 Rust 1.100.0을 사용했습니다.

```sh
git clone https://github.com/chainofdive/AmberBeak.git
cd AmberBeak
make bundle
open build/AmberBeak.app
```

현재 Mac의 CPU에 맞춰 빌드합니다. 기본 앱은 로컬용 임시 서명을 사용합니다. 다른 기기에 배포하려면 [패키징 안내](RELEASING.md)를 확인하세요. 원본 dbui와는 설정과 키체인 항목이 분리됩니다. 직접 빌드한 앱에서는 자동 업데이트를 실행하지 않습니다.

기본 아이콘은 오리와 데이터베이스를 합친 **Lagoon**입니다. [세 가지 디자인](RELEASING.md#app-icons)을 비교하고 `make bundle ICON=grid` 또는 `make bundle ICON=prompt`로 다른 아이콘을 사용할 수 있습니다.

Windows에서는 MSVC 빌드 도구가 필요합니다. Linux 의존성은 [빌드 설정](.github/workflows/desktop.yml)을 참고하세요. 두 플랫폼에서 `cargo run --release --locked -p amberbeak`으로 실행할 수 있습니다. Windows에서 SSH 터널을 지정한 연결은 차단됩니다.

## 기존 연결 가져오기

앱에서 **Import Connections…**를 열면 DataGrip, TablePlus, DBeaver, Sequel Ace의 연결 설정을 검토할 수 있습니다. 필요한 행만 직접 선택하세요. 새 연결은 읽기 전용으로 시작합니다. DataGrip 비밀번호, SQL 기록이나 DB 데이터는 옮기지 않습니다.

배포판과 설정용 CLI를 함께 설치하려면 해당 버전의 저장소에서 다음 명령을 실행하세요. AWS 인증서를 사용하지 않으면 `--with-rds-ca`를 생략할 수 있습니다.

```sh
./scripts/install-macos.sh --release --with-rds-ca
~/.local/bin/amberbeak sources datagrip --json
```

[설정용 CLI와 선택형 MCP](docs/CLI.md)는 미리보기, 백업, 프로젝트 설정과 진단을 지원합니다. MCP는 로컬에서 설정 조회와 미리보기만 제공합니다. SQL을 실행하거나 연결을 저장할 수 없습니다.

## Redis와 ElastiCache

[다른 Mac에서 Redis만 가져오는 방법](docs/REDIS.ko.md)에 기존 앱 업데이트와 Codex·Claude Code용 요청문을 정리했습니다. **Import from DataGrip → Redis only**로 연결을 고릅니다. 쓰기용은 해당 행의 **Read only**를 눌러 변경합니다.

**⌘F**로 키 이름이나 `session:*` 같은 패턴을 검색합니다. 타입, 값, 남은 만료 시간을 확인하고 내용 수정, 키 삭제, TTL 설정·해제 전에 대상을 검토합니다. 일반 Redis와 클러스터 모드가 꺼진 ElastiCache에서 인증 없는 접속, 비밀번호, ACL 사용자와 TLS를 지원합니다. ElastiCache IAM과 Cluster, Sentinel은 지원하지 않습니다.

## SQL 연결과 조회

1. 시작 화면에서 DB 종류를 선택합니다. PostgreSQL과 MySQL은 호스트, 포트, 사용자, 비밀번호와 DB 이름을 입력합니다. SQLite는 **Browse…**로 파일을 고릅니다.
2. **Test**로 접속을 확인하고 **Save & Connect**를 누릅니다. 서버 인증서와 호스트 이름을 확인하려면 **Verify host**를 선택하고 필요한 CA 파일을 지정합니다. **Preferred**는 암호화되지 않은 연결로 전환될 수 있습니다.
3. 왼쪽에서 테이블을 선택하면 기본 500행을 먼저 읽습니다. 하단의 **Count rows**를 누르면 정확한 전체 건수를 조회합니다. 셀을 더블클릭해 수정한 뒤 하단의 **Staged changes**에서 변경 내역을 확인합니다.
4. 다른 세션이 같은 셀을 수정했거나 삭제할 행이 바뀌면 일괄 저장을 중단합니다. 서버 값과 내 변경을 확인하고 최신 데이터를 기준으로 다시 편집하세요.

왼쪽 **Connections**에서 저장한 연결을 열고 세로 목록에서 전환합니다. 각 연결의 SQL과 테이블 탭은 작업 영역 위에 따로 표시됩니다. 실행 전에 상단의 연결 이름과 환경 배지를 확인하세요.

- **SQL**은 빈 편집기를 새 탭으로 엽니다.
- **DB**는 같은 MySQL 또는 PostgreSQL 서버에서 다른 데이터베이스를 엽니다. DB마다 왼쪽에 별도 탭이 생기고, 다시 선택하면 이전 작업으로 돌아갑니다. 저장한 연결의 기본 DB와 읽기 전용 설정은 그대로 유지됩니다. SQLite에서는 저장한 연결 목록이 열립니다.
- **Table**은 테이블 이름이나 `스키마.테이블`로 검색합니다. Enter를 누르면 선택한 테이블이 열립니다.

| 작업 | macOS | Windows · Linux |
|---|---|---|
| [설정 열기](docs/SETTINGS.ko.md) | ⌘, 또는 ⌘; | Ctrl+, 또는 Ctrl+; |
| 새 연결 | ⌘N | Ctrl+N |
| 테이블 찾기 | ⌘P | Ctrl+P |
| 새 SQL 탭 | ⌘E | Ctrl+E |
| 선택한 SQL 또는 현재 구문 실행 | ⌘Return | Ctrl+Enter |
| 실행 중인 쿼리 중지 | ⌘. | Ctrl+. |
| 실행 계획 조회 | ⌘⌥E | Ctrl+Alt+E |
| 세션과 잠금 대기 확인 | ⌘⌥A | Ctrl+Alt+A |
| 현재 탭의 변경 저장 | ⌘S | Ctrl+S |
| 명령 검색 | ⌘⇧P | Ctrl+Shift+P |

## 작업에 맞는 메뉴 고르기

- SQL 결과는 구문당 **기본 500행**입니다. 편집기 위 **Row limit**을 눌러 1~10,000행으로 조정할 수 있습니다. 다음 실행부터 적용되며 기존 결과는 유지됩니다.
- SQL 결과 탭의 **Export**는 화면에 불러온 결과만 저장합니다. 전체 데이터가 필요하면 **Query → Run to CSV**를 사용하세요. 이 명령은 쿼리를 새로 한 번 실행하므로 직전 결과와 값이 달라질 수 있습니다.
- **Structure**에서 변경 SQL을 검토합니다. MySQL은 스키마를 변경하는 도중 오류가 발생해도 앞선 구문이 이미 적용될 수 있습니다. 다시 시도하기 전에 반영된 결과를 확인하세요.
- **Connection → Server Activity**에서 실행 중인 세션과 차단 관계를 확인합니다. 표시 정보와 취소 권한은 서버 설정에 따라 달라집니다. 취소 직전에 대상이 바뀌면 취소가 거부될 수 있습니다.
- **Query → Explain Query**는 추정 계획을 요청합니다. `EXPLAIN ANALYZE`를 SQL 편집기에서 직접 실행하면 대상 SQL도 실행될 수 있습니다.

## 운영 연결과 AWS

운영 연결에는 **Production** 태그를 지정하세요. 자동 SQL 기록, SQL 탭의 내용 복원, 외부 도우미를 끄고 변경 작업에 추가 확인을 요청합니다. 수동으로 저장한 쿼리와 내보낸 파일은 별도로 관리해야 합니다. 읽기 전용 권한은 DB 계정에도 적용하세요.

일반 비밀번호 접속에는 AWS 도구가 필요 없습니다. RDS·Aurora IAM 접속에는 [AWS CLI v2](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html), 접속 권한이 있는 프로필, 실제 DB 엔드포인트와 인증서가 필요합니다. **AWS IAM**을 선택하고 프로필과 리전을 입력하세요. IAM Identity Center를 쓴다면 **SSO login**을 눌러 브라우저에서 인증합니다. [연결 절차와 검증 범위](docs/AWS.md)를 참고하세요.

## 앱 설정

오른쪽 위 슬라이더 메뉴를 열면 **About AmberBeak** 옆에 현재 버전이 표시됩니다. Mac에서는 **AmberBeak → About AmberBeak**으로도 확인할 수 있습니다. 인터넷 연결은 필요하지 않습니다.

**⌘,** 또는 **⌘;** 로 [설정 화면](docs/SETTINGS.ko.md)을 여세요. 오른쪽 위 슬라이더 아이콘에서 **Settings…** 를 선택해도 됩니다. 연결하기 전에도 사용할 수 있습니다.

- **General**에서 SQL 결과 행 수와 테이블 페이지 크기, 쿼리 실행 시간 제한을 바꿀 수 있습니다. 테이블은 기본 500행씩 열립니다. 실행 시간 제한은 기본 0초이며, 연결별로 양수를 지정하면 해당 값이 우선합니다.
- 실행 기록과 이전 세션 복원은 각각 켜거나 끌 수 있습니다. 기본값은 둘 다 켜짐입니다. SQL 초안도 자동으로 저장되지 않게 하려면 두 설정을 모두 끄세요. 기존 기록은 유지됩니다.
- **Appearance**에서 테마, 화면 배율과 반투명 효과를 조정할 수 있습니다.

## 이전 버전 사용자를 위한 안내

처음 설치하면 운영체제의 설정 폴더 아래 `amberbeak`에 설정을 저장합니다. 비밀번호는 운영체제의 자격 증명 저장소에서 `com.chainofdive.amberbeak` 서비스로 관리합니다. `AMBERBEAK_CONFIG_DIR`을 지정하면 경로별로 설정과 자격 증명이 분리됩니다. 앱을 삭제해도 설정은 남습니다.

이 프로젝트의 이전 DuckDB 데스크톱 미리보기를 사용했다면 먼저 이전 앱을 종료하세요. 새 설정 폴더가 없고 `duckdb-desktop`에 저장한 데이터가 있으면 해당 폴더와 기존 키체인 항목을 그대로 사용합니다. macOS가 키체인 접근 승인을 다시 요청할 수 있습니다. 기존에 별도 경로를 지정했다면 `DUCKDB_DESKTOP_CONFIG_DIR`을 유지하세요. 두 환경 변수를 모두 설정하면 새 변수가 우선합니다.

AmberBeak은 [분석용 데이터베이스 DuckDB](https://duckdb.org/)와 독립된 프로젝트이며 `.duckdb` 파일은 지원하지 않습니다.

## 라이선스

원본과 변경한 소스는 [MIT](LICENSE), 번들 글꼴 Geist Mono는 [SIL OFL](crates/dbui-ui/assets/fonts/OFL.txt)을 따릅니다. 외부 라이브러리는 개별 라이선스가 적용됩니다. Mac 앱의 `Contents/Resources/ThirdPartyNotices.txt`에 의존성 고지를 포함합니다.
