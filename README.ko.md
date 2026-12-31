<img align="right" src="packaging/icons/Lagoon.svg" alt="오리와 데이터베이스 아이콘" width="88">

# AmberBeak

[English](README.md) · **[Mac용 앱 받기](https://github.com/chainofdive/AmberBeak/releases/latest)** · [SQLite 체험](#sqlite-샘플로-체험하기) · [성능 측정](docs/PERFORMANCE.ko.md) · [dbui와 비교](#원작-dbui와의-차이)

**PostgreSQL, MySQL, MariaDB, SQLite, 단일 서버 Redis**를 지원하는 무료 데스크톱 앱입니다. **SQL Server와 MongoDB**는 읽기 전용으로 지원합니다. 왼쪽에서 연결을 전환해도 DB별로 SQL과 테이블 탭이 유지됩니다. 쿼리를 실행하기 전에 상단에서 접속 환경을 확인하세요.

**AmberBeak 0.6.0** · [MIT](LICENSE) · Apple Silicon, macOS 12 이상 · 가입이나 결제가 필요 없고 연결·탭 수에 제한이 없습니다.

[![매장 10곳의 매출을 SQL로 집계하고 오른쪽에서 송도점의 상세 결과를 확인하는 화면](docs/screenshots/sales-query.png)](docs/screenshots/sales-query.png)

<p align="center">
<a href="docs/screenshots/read-only.png"><img src="docs/screenshots/read-only.png" alt="운영 및 읽기 전용 배지와 주문 501~720번째 행이 표시된 두 번째 페이지" width="32%"></a>
<a href="docs/screenshots/products.png"><img src="docs/screenshots/products.png" alt="밝은 테마에서 한글과 영어로 된 상품명과 제주 말차 상세 정보를 확인하는 화면" width="32%"></a>
<a href="docs/screenshots/staged-changes.png"><img src="docs/screenshots/staged-changes.png" alt="두 상품의 가격과 재고를 저장하기 전에 기존 값과 변경할 값을 비교하는 화면" width="32%"></a>
</p>

*macOS용 AmberBeak 0.5.3에서 촬영했습니다. 개발·스테이징·운영 연결은 모두 샘플 파일의 복사본입니다. 이미지를 누르면 확대됩니다.*

## SQLite 샘플로 체험하기

**[lagoon.sqlite 받기](docs/sample/lagoon.sqlite?raw=true)** · 가상의 커피 전문점 ‘라군 커피’의 매장 10곳, 상품 20개, 주문 720건이 들어 있습니다. 서버나 Docker를 설치할 필요 없이 파일 하나로 체험할 수 있습니다.

1. 시작 화면에서 **SQLite**를 선택합니다. 앱을 사용 중이라면 **⌘N**으로 새 연결을 열고 **SQLite**를 선택합니다.
2. **Browse…** 버튼으로 `lagoon.sqlite`를 고른 뒤 연결 이름을 `Lagoon Coffee`로 지정하고 **Save & Connect**를 누릅니다.
3. 상단 **SQL**을 누르고 아래 쿼리를 붙여 넣은 뒤 **⌘Return**으로 실행합니다. Windows와 Linux에서는 Ctrl+Enter를 누릅니다.

```sql
SELECT store, city,
       COUNT(*) AS orders,
       COUNT(DISTINCT nickname) AS members,
       SUM(units) AS units,
       SUM(total_krw) AS revenue_krw,
       ROUND(AVG(total_krw)) AS avg_krw
FROM order_totals
WHERE status = 'paid'
GROUP BY store, city
ORDER BY revenue_krw DESC;
```

환불과 취소를 제외한 매장별 매출이 10행으로 나옵니다. 첫 행에 **송도점(Songdo)** 매출 **1,869,200원**과 결제 완료 주문 **72건**이 표시됩니다.

편집도 해보려면 **Table**에서 `products`를 연 뒤 **제주 말차**의 `stock` 셀을 더블클릭해 `18`을 `30`으로 바꿔 보세요. Return을 누르고 하단 **Staged changes**를 펼치면 변경 전후를 비교할 수 있습니다. **Discard**를 누르면 원래 값으로 돌아갑니다. 이미 저장했다면 샘플을 다시 받거나 [생성 SQL](docs/sample/lagoon.sql)로 새 파일을 만들 수 있습니다.

## 원작 dbui와의 차이

AmberBeak은 [JosueRhea의 dbui 0.6.0](https://github.com/JosueRhea/dbui/tree/878e60bef27403571b23301a9230be09a29e6d7e)을 포크한 프로젝트입니다. Rust와 GPUI로 만든 데스크톱 앱, SQL 편집기, 편집 가능한 그리드, SSH 터널과 환경 태그는 원작에서 이어받았습니다. 아래 표는 [포크 시점부터 AmberBeak 0.6.0까지의 변경 내역](https://github.com/chainofdive/AmberBeak/compare/878e60bef27403571b23301a9230be09a29e6d7e...v0.6.0)을 기준으로 작성했습니다.

| dbui 0.6.0 | AmberBeak 0.6.0에서 달라진 점 |
|---|---|
| 상단 제목 표시줄에 연결 탭 배치 | 왼쪽에서 연결을 전환하고 상단에서 **SQL**, **DB**, **Table**을 선택합니다. macOS에서는 제목 표시줄이나 작업 탭의 **+** 오른쪽 빈 곳을 끌어 창을 다른 화면으로 옮길 수 있습니다. |
| PostgreSQL, MySQL, SQLite 지원 | [단일 서버 Redis](docs/REDIS.ko.md)와 MariaDB에서 조회·편집할 수 있고 SQL Server와 MongoDB는 읽기 전용으로 사용할 수 있습니다. |
| TablePlus 연결 가져오기 | DataGrip, DBeaver, Sequel Ace도 지원합니다. 저장 전에 미리 볼 수 있고 기본값은 읽기 전용입니다. |
| 비밀번호, TLS, SSH 터널 지원 | [RDS·Aurora IAM](docs/AWS.md), AWS SSO 로그인, TLS 호스트 이름 검증을 추가했습니다. |
| 그리드 변경 내용 검토 후 저장 | 행을 수정하거나 삭제할 때 다른 세션의 변경과 충돌하는지 확인합니다. |
| 행 제한에 걸린 SQL 결과를 내보낼 때 쿼리 재실행 | **Export**는 화면에 불러온 행을 저장합니다. **Run to CSV**를 선택하면 쿼리를 다시 실행해 전체 결과를 저장합니다. |
| 환경별 색상과 운영 DB 쓰기 전 확인 | Production 연결에서 SQL 자동 기록, 편집기 초안 복원, 외부 도우미도 끕니다. |
| 자체 업데이트를 지원하는 유니버설 DMG | 서명과 Apple 공증을 마친 Apple Silicon용 ZIP을 배포하고 GitHub Releases와 Sparkle로 업데이트합니다. |

[검증 결과](docs/VALIDATION.md) · [빌드 및 테스트](https://github.com/chainofdive/AmberBeak/actions/workflows/desktop.yml)

## Mac에 설치하기

**[GitHub Releases에서 받기](https://github.com/chainofdive/AmberBeak/releases/latest)** · Apple Silicon, macOS 12 이상

1. `AmberBeak-…-macos-arm64.zip`을 풀고 **AmberBeak.app**을 응용 프로그램 폴더로 옮깁니다. Rust 설치는 필요 없습니다. 처음에는 샘플이나 개발용 DB에서 접속과 저장을 확인하세요.
2. 0.4.0 이하를 사용 중이면 작업을 저장하고 앱을 종료한 뒤 같은 위치의 앱을 한 번 교체합니다. 설치 스크립트를 썼다면 아래 `--release` 명령에 `--replace`를 추가하면 이전 앱을 백업하고 CLI 링크를 유지합니다.
3. 0.5.0 배포판부터 하루에 한 번 GitHub에서 새 버전을 확인하고 설치 전에 묻습니다. **AmberBeak → Check for Updates…** 메뉴에서 직접 확인할 수 있습니다. [설정에서 자동 확인을 끄는 방법](docs/SETTINGS.ko.md#다른-mac에서-업데이트)도 참고하세요.

## 소스에서 실행하기

**MariaDB**에서 조회, 편집, 트랜잭션을 지원합니다. **SQL Server**와 **MongoDB**는 읽기 전용으로 사용할 수 있습니다. [DB별 지원 범위와 순서](docs/DATABASES.ko.md)에서 연결 방식과 제약을 확인하세요.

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

[새 Mac에 설치하고 DataGrip 연결 가져오기](docs/MAC-DATAGRIP.ko.md)에서 Aurora MySQL 8, AWS IAM과 SSO 설정 순서, Codex와 Claude Code에 붙여 넣을 요청문을 확인할 수 있습니다.

앱의 **Import Connections…** 메뉴에서 DataGrip, TablePlus, DBeaver, Sequel Ace의 연결 설정을 검토할 수 있습니다. 필요한 행만 직접 선택하세요. 가져온 연결은 기본적으로 읽기 전용입니다. DataGrip 비밀번호, SQL 기록이나 DB 데이터는 옮기지 않습니다.

배포판과 설정용 CLI를 함께 설치하려면 해당 버전의 저장소에서 다음 명령을 실행하세요. AWS 인증서를 사용하지 않으면 `--with-rds-ca`를 생략할 수 있습니다.

```sh
./scripts/install-macos.sh --release --with-rds-ca
~/.local/bin/amberbeak sources datagrip --json
```

[설정용 CLI와 선택형 MCP](docs/CLI.md)는 미리보기, 백업, 프로젝트 설정과 진단을 지원합니다. 기본 MCP는 로컬에서 설정 조회와 미리보기만 제공합니다. 시작할 때 읽기 전용 비운영 연결과 공개할 열을 지정하면 해당 열만 조회할 수 있습니다. 임의 SQL과 설정 변경은 허용하지 않습니다.

## Redis와 ElastiCache

[다른 Mac에서 Redis만 가져오는 방법](docs/REDIS.ko.md)에 기존 앱 업데이트와 Codex·Claude Code용 요청문을 정리했습니다. **Import from DataGrip → Redis only**로 연결을 고릅니다. 쓰기용은 해당 행의 **Read only**를 눌러 변경합니다.

**⌘F**로 키 이름이나 `session:*` 같은 패턴을 검색합니다. 타입, 값, 남은 만료 시간을 확인하고 내용 수정, 키 삭제, TTL 설정·해제 전에 대상을 검토합니다. 일반 Redis와 클러스터 모드가 꺼진 ElastiCache에서 인증 없는 접속, 비밀번호, ACL 사용자와 TLS를 지원합니다. ElastiCache IAM과 Cluster, Sentinel은 지원하지 않습니다.

## SQL 연결과 조회

1. 시작 화면에서 DB 종류를 선택합니다. PostgreSQL과 MySQL은 호스트, 포트, 사용자, 비밀번호와 DB 이름을 입력합니다. SQLite는 **Browse…** 버튼으로 파일을 고릅니다.
2. **Test**로 접속을 확인하고 **Save & Connect**를 누릅니다. 서버 인증서와 호스트 이름을 확인하려면 **Verify host**를 선택하고 필요한 CA 파일을 지정합니다. **Preferred**는 암호화되지 않은 연결로 전환될 수 있습니다.
3. 왼쪽에서 테이블을 선택하면 기본 500행을 먼저 읽습니다. 하단의 **Count rows**를 누르면 정확한 전체 건수를 조회합니다. 셀을 더블클릭해 수정한 뒤 하단의 **Staged changes**에서 변경 내역을 확인합니다.
4. 다른 세션이 같은 셀을 수정했거나 삭제할 행이 바뀌면 일괄 저장을 중단합니다. 서버 값과 내 변경을 확인하고 최신 데이터를 기준으로 다시 편집하세요.

왼쪽 **Connections**에서 저장한 연결을 열고 세로 목록에서 전환합니다. 각 연결의 SQL과 테이블 탭은 작업 영역 위에 따로 표시됩니다. 실행 전에 상단의 연결 이름과 환경 배지를 확인하세요.

- 도구 모음 버튼에 마우스를 올리면 기능 설명과 사용할 수 있는 단축키가 표시됩니다.
- **SQL**은 빈 편집기를 새 탭으로 엽니다.
- **MongoDB**에 연결하면 상단에서 **Find · DB · Collection**을 사용할 수 있습니다. 컬렉션에서 **⌘F**를 누르고 `{"status":"paid"}`처럼 입력하세요. **Find**는 현재 컬렉션의 [JSON 조회 양식](docs/DATABASES.ko.md#mongodb)을 엽니다.
- **DB**는 같은 MySQL, MariaDB, PostgreSQL, SQL Server 또는 MongoDB 서버에서 다른 데이터베이스를 엽니다. DB마다 왼쪽에 별도 탭이 생기고, 다시 선택하면 이전 작업으로 돌아갑니다. 저장한 연결의 기본 DB와 읽기 전용 설정은 그대로 유지됩니다. SQLite에서는 저장한 연결 목록이 열립니다.
  - MySQL에서는 현재 연결에서 확인한 DB 목록을 먼저 보여주고 뒤에서 갱신합니다. 갱신에 실패해도 기존 목록과 검색어가 유지됩니다. **Retry**를 눌러 다시 시도할 수 있습니다.
- **Table**은 테이블 이름이나 `스키마.테이블`로 검색합니다. Enter를 누르면 선택한 테이블이 열립니다.
- 설정 옆의 **↻**는 테이블과 뷰 목록만 갱신합니다. 테이블의 행을 다시 읽으려면 결과 도구 모음의 **↻** 또는 **⌘R**(Windows·Linux에서는 Ctrl+R)을 누르세요. SQL 탭에서는 선택한 SQL이나 커서가 있는 구문을 실행합니다. 데이터 변경문도 실행될 수 있으니 먼저 내용을 확인하세요.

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

[실습 가이드](docs/WORKFLOWS.ko.md)에서 라군 커피의 재고를 비교하고 주문과 고객을 조인해 보세요. 기존 설정과 분리한 샘플 연결 두 개로 화면을 나누고 파일을 조인해 볼 수 있습니다.

- `SELECT * FROM orders o JOIN customers c ON `처럼 ON 뒤에 공백을 입력하면 단일 열 외래 키를 바탕으로 조인 조건을 제안합니다. JOIN 대상 테이블이나 별칭 뒤에 공백을 넣고 **Ctrl+Space**를 누르면 ON까지 제안합니다. **Tab**으로 선택하세요. 여러 스키마에 같은 테이블이 있으면 스키마 이름도 입력하세요.
- **⌘O**(Windows·Linux에서는 Ctrl+O)로 UTF-8 CSV·TSV·JSON·JSON Lines와 Excel `.xlsx` 파일을 여러 개 열거나 창으로 드래그하세요. 임시 읽기 전용 SQLite DB에 파일 또는 표시 상태인 시트마다 테이블이 만들어집니다. JSON은 객체의 키를, CSV·TSV와 Excel은 첫 행을 열 이름으로 사용합니다. 중첩된 값은 `json_extract`로 꺼낼 수 있습니다. CSV·TSV 값은 텍스트이며 Excel 수식은 마지막 저장값만 읽습니다. SQL 탭에서 여러 테이블을 JOIN할 수 있습니다. 임시 연결을 닫거나 앱을 정상 종료하면 임시 DB를 정리합니다. 파일을 보다가 앱을 종료했다면 다음 시작 시 접속할 서버를 직접 고릅니다. 기존 테이블에 행을 추가하는 Import CSV와 구분하세요. 한 번에 32 MiB, 64개 테이블, 테이블당 512열, 전체 100만 셀까지 열 수 있습니다.
- **Split**을 누르면 두 탭을 나란히 표시합니다. 탭이 하나면 옆에 빈 SQL 편집기를 엽니다. 활성 영역에서 다른 테이블·SQL 탭이나 DB 연결을 고를 수 있습니다. 반대쪽의 **Focus**를 누르고 해당 영역의 연결 이름과 환경을 확인한 뒤 편집하거나 실행하세요. 가운데 경계선을 드래그해 너비를 바꾸고 **Unsplit**으로 두 탭을 닫지 않고 분할을 해제합니다.
- API 호출 전후를 확인하려면 테이블을 열거나 SELECT를 실행한 뒤 **Compare**에서 중복과 NULL이 없는 키 열을 하나 이상 골라 **Set baseline**을 누르세요. API 호출 후 같은 탭에서 테이블을 새로고침하거나 같은 SELECT를 다시 실행합니다. 새로 보이는 행은 녹색, 바뀐 셀은 주황색이며 **View changes**에서 이전 값과 새 값을 볼 수 있습니다. 조회 범위에서 사라진 행은 페이지 밖으로 이동했을 수 있습니다. 테이블의 페이지·필터·정렬과 조회 열을 유지하세요. 저장 전 편집 내용은 비교에서 제외됩니다. 기준 결과는 탭마다 최대 16 MiB까지 메모리에 보관하고 **Reset**으로 지울 수 있습니다.
- 세션 복원이 켜져 있을 때 SQL 탭의 **Snapshot → Save locally**를 누르면 다음 실행 시 결과를 복원합니다. SQL은 다시 실행하지 않습니다. 복원한 결과에는 저장 시각(UTC)이 표시되며, 현재 서버 데이터나 편집기의 SQL과 다를 수 있습니다. 설정 폴더의 `query-snapshots`에 **암호화하지 않은 JSON**으로 저장하므로 민감한 데이터에는 사용하지 마세요. Production 연결과 Pin 탭에서는 저장할 수 없습니다. 결과당 4 MiB, 세션 전체는 보관할 행 기준 32 MiB까지입니다. **Remove file**, 결과 교체, 탭 닫기, 연결 해제 또는 세션 복원 끄기로 파일을 삭제합니다.
- SQL 결과는 구문당 **기본 500행**입니다. 편집기 위 **Row limit**을 눌러 1~10,000행으로 조정할 수 있습니다. 다음 실행부터 적용되며 기존 결과는 유지됩니다.
- SQL 결과 탭의 **Export**는 화면에 불러온 결과만 저장합니다. 전체 데이터가 필요하면 **Query → Run to CSV**를 사용하세요. 이 명령은 쿼리를 새로 한 번 실행하므로 직전 결과와 값이 달라질 수 있습니다.
- **Structure**에서 변경 SQL을 검토합니다. MySQL은 스키마를 변경하는 도중 오류가 발생해도 앞선 구문이 이미 적용될 수 있습니다. 다시 시도하기 전에 반영된 결과를 확인하세요.
- **Connection → Server Activity**에서 실행 중인 세션과 차단 관계를 확인합니다. 표시 정보와 취소 권한은 서버 설정에 따라 달라집니다. 취소 직전에 대상이 바뀌면 취소가 거부될 수 있습니다.
- **Query → Explain Query**는 추정 계획을 요청합니다. `EXPLAIN ANALYZE`를 SQL 편집기에서 직접 실행하면 대상 SQL도 실행될 수 있습니다. 실측 행 수가 포함된 계획에서는 단계별로 1회당 예상 행 수와 실제 행 수를 비교합니다. [두 수가 크게 다른 단계를 찾는 예제](docs/WORKFLOWS.ko.md#7-실행-계획에서-행-수-차이-찾기)를 확인하세요.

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
