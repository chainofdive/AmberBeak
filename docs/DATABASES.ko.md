# 데이터베이스 지원 범위와 우선순위

AmberBeak 0.6.0은 PostgreSQL, MySQL, SQLite, 단일 서버 Redis에 더해 MariaDB, SQL Server와 MongoDB를 지원합니다. SQL Server와 MongoDB는 읽기 전용입니다.

## 우선순위를 정한 기준

[Stack Overflow Developer Survey 2026의 Databases 항목](https://survey.stackoverflow.co/2026/technology/data/databases)에서 지난 1년 동안 개발에 사용한 DB를 물었습니다. 전체 응답자 12,061명의 복수 선택 결과입니다. 이 수치로 국내 점유율이나 AmberBeak 사용자의 실제 수요를 추정하기는 어렵습니다.

| 순서 | DB | 응답 비율 |
|---|---|---:|
| 기존 지원 | PostgreSQL | 57.9% |
| 기존 지원 | SQLite | 42.1% |
| 기존 지원 | MySQL | 35.1% |
| 기존 지원 | Redis | 28.3% |
| 1 | Microsoft SQL Server | 27.1% |
| 2 | MariaDB | 20.3% |
| 3 | MongoDB | 19.0% |
| 후속 검토 | Elasticsearch | 14.8% |
| 후속 검토 | Oracle | 9.4% |
| 후속 검토 | DynamoDB | 9.3% |

자료 출처는 Stack Exchange Inc.의 Stack Overflow Developer Survey입니다. 원자료는 [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/)으로 제공됩니다.

## Microsoft SQL Server

1. **⌘N → SQL Server**에서 서버 주소, TCP 포트(기본 1433), SQL 로그인과 암호를 입력하세요. Database를 비우면 로그인 계정의 기본 DB를 사용합니다.
2. 기본 **Verify host**는 서버 인증서를 검증합니다. 사설 인증기관(CA)을 사용하면 해당 CA 파일을 선택하세요. **Required**는 통신을 암호화하지만 서버 인증서를 검증하지 않습니다. 공유 네트워크나 운영 서버에서는 **Verify host**를 사용하세요.
3. **DB**로 다른 데이터베이스를 열고 **Table**로 테이블과 뷰를 찾을 수 있습니다. 스키마, 열, 기본 키, 단일 열 외래 키와 인덱스를 탐색할 수 있습니다.
4. **SQL**에서는 한 번에 SELECT 하나를 실행하세요. CTE, TOP, 키에 따른 비교, FK JOIN 추천, 페이징, 정렬, 조건 검색, CSV 내보내기를 지원합니다. 기본 키가 없는 테이블을 여러 페이지로 조회할 때는 고유한 정렬 조건을 지정하세요.

읽기 전용 미리보기입니다. 서버에서도 대상 데이터만 SELECT할 수 있는 계정을 사용하세요. 클라이언트가 쓰기 구문을 거르지만 계정 권한을 대체할 수 없습니다. 일부 T-SQL 확장 문법도 차단될 수 있습니다. 통합 인증, 이름이 지정된 인스턴스 자동 탐색, SSH, 쓰기 및 스키마 변경, 세션 관리, 실행 계획, 전체 덤프와 MCP 조회는 지원하지 않습니다.

### 개발자 검증

격리된 SQL Server 2022 인스턴스에 테스트 전용 SQL 로그인 `amber_reader`를 만든 뒤 [SQL Server 테스트 데이터](../crates/dbui-driver/tests/fixtures/sqlserver.sql)를 관리자 권한으로 실행합니다. 테스트 자체는 이 로그인으로 읽기만 합니다. 포트는 루프백에만 공개합니다.

임시 포트와 임시 비밀번호를 각각 `AMBER_TEST_SQL_PORT`, `AMBER_TEST_SQL_PASSWORD`에 설정합니다. 테스트 전용 CA로 서명한 인증서를 쓸 때는 PEM 경로를 `AMBER_TEST_SQL_CA`에 넣습니다. 시스템에서 신뢰하지 않는 인증서여야 거부 테스트도 가능합니다. 이 값들이 포함된 파일은 저장소에 추가하지 마세요.

```sh
cargo test --locked --workspace --test sqlserver -- --ignored
cargo test --locked --workspace sqlserver_profile_prepares -- --test-threads=1
```

## MariaDB

**⌘N → MariaDB**를 선택한 다음 호스트, 포트(기본 3306), 사용자 이름과 암호를 넣으세요. Database를 비워 두면 접근할 수 있는 DB 목록을 봅니다. **Verify host**로 서버 인증서를 확인할 수 있습니다. 기존 MySQL 프로필로 MariaDB에 연결하면 서버 버전으로 엔진을 식별합니다. 저장된 프로필을 다시 쓰지 않습니다.

MariaDB 10.11.20 및 11.4.14에서 테이블 탐색, 단일 열 외래 키, 문자열 기본값, 인덱스, 한글과 BIT 저장, SQL 편집기의 트랜잭션과 롤백, 읽기 전용 연결, 실행 중 쿼리 취소를 확인했습니다. 세션 목록은 조회 전용입니다. 서버 식별자를 제공하지 않는 구버전에서는 별도 연결로 KILL을 보내지 않습니다. MariaDB 프로필에는 RDS IAM 옵션을 제공하지 않습니다.

### 개발자 검증

Docker와 Python 3이 있으면 [검증 스크립트](../scripts/test-mariadb.py)를 실행합니다. 기본으로 10.11과 11.4를 차례로 검사합니다. `--version 11.4`처럼 하나만 지정할 수도 있습니다. 필터를 건 테이블에서 변경을 저장하고, 다른 세션에서 같은 행을 변경했을 때 덮어쓰기를 막는지 확인한 후 컨테이너를 삭제합니다.

```sh
python3 scripts/test-mariadb.py
```

직접 검증하는 경우에는 루프백에서 실행하는 임시 서버와 전용 DB `amber_workflows`, 이 DB에만 생성·변경 권한이 있는 `amber_test` 로그인을 사용합니다. 포트와 임시 비밀번호를 `AMBER_TEST_MARIA_PORT`, `MARIADB_PASSWORD`로 설정하고 아래 명령을 실행합니다. 테스트는 고유한 이름의 테이블을 생성하고 정상 종료 시 삭제합니다.

```sh
cargo test --locked --workspace --test mariadb -- --ignored
cargo test --locked --workspace --lib an_edit_under_a_filter_commits_against_mariadb
```

## MongoDB

1. **⌘N → MongoDB**에서 호스트 한 개, 포트(기본 27017), 조회할 Database와 사용자 계정을 입력합니다. **Auth DB**는 사용자가 생성된 데이터베이스입니다. 직접 만들 때 기본값은 `admin`이고 **DB**로 조회 대상을 바꿔도 유지됩니다. URL로 가져올 때는 [MongoDB 연결 옵션](https://www.mongodb.com/docs/manual/reference/connection-string-options/)에 따라 `authSource`, URL 경로의 DB, `admin` 순서로 정합니다.
2. 기본 **Verify host**를 권장합니다. 사설 CA를 사용하는 경우 CA 파일을 지정하세요. 암호화하지 않는 로컬 테스트 서버에는 **Disabled**를 사용할 수 있습니다.
3. **Collection**에서 컬렉션이나 뷰를 열고 **⌘F**를 누른 뒤 `{"status":"paid"}`처럼 JSON 조건을 입력합니다. 표에는 `_id`와 전체 문서가 표시됩니다. 열을 임의로 추론하지 않아 문서마다 다른 필드도 볼 수 있습니다.
4. **Find**를 누르면 현재 컬렉션 이름을 담은 JSON 양식이 열립니다. 조건과 정렬을 조정한 뒤 **⌘↵**로 전체 요청 한 개를 실행합니다.

예를 들어 아래 요청은 금액이 20 이상인 주문을 금액순으로 정렬한 뒤 `_id`와 `store`를 최대 10개까지 보여줍니다.

```json
{
  "collection": "orders",
  "filter": { "amount": { "$gte": 20 } },
  "projection": { "store": 1 },
  "sort": { "amount": -1 },
  "skip": 0,
  "limit": 10
}
```

- `filter`는 중첩 필드, 비교·논리 조건과 `$oid`·`$date` 등 Extended JSON 값을 지원합니다. `projection`에는 표시할 필드 최대 128개를 1 또는 true로 지정합니다. `_id`는 유지됩니다.
- 정렬 필드 한 개를 오름차순(1) 또는 내림차순(-1)으로 지정합니다. 값이 같으면 `_id` 순으로 보여줍니다. 조회 중 다른 사용자가 데이터를 수정하면 페이지 경계가 바뀔 수 있습니다.
- `limit`은 1~10,000입니다. 화면에서는 앱의 행 제한도 적용됩니다. **Run to CSV**는 화면 행 제한과 무관하게 다시 조회합니다. 요청에 지정한 `limit`은 그대로 적용하며, 생략하면 조건에 맞는 전체 문서를 내보냅니다. JSON 내보내기는 문서 배열을 만듭니다. Relaxed Extended JSON은 숫자의 원래 BSON 크기를 구별하지 않으므로 백업용으로는 적합하지 않습니다.
- 미리보기 결과가 32 MiB를 초과하면 범위를 줄여 달라고 안내합니다. 요청 크기는 최대 256 KiB입니다. SQL 기록, 세션 복원, 결과 스냅샷과 외부 도우미에는 Find 요청을 전달하지 않습니다.
- 읽기 전용 계정을 권장합니다. 쓰기, JavaScript, 임의 명령, 집계 파이프라인, SSH, SRV 및 복제 세트 자동 탐색, MCP 조회는 지원하지 않습니다. 중지하면 대기 중인 결과를 버립니다. 서버에서는 이미 요청한 작업이 끝날 때까지 실행될 수 있습니다.

### 개발자 검증

Docker, OpenSSL, Python 3이 있는 Mac에서 `python3 scripts/test-mongodb.py`를 실행하면 TLS 전용 임시 서버와 조회 계정을 만듭니다. 이 스크립트는 잘못된 호스트 이름의 거부, 인증서 확인, 조회 및 GPUI 동작을 검증한 뒤 컨테이너와 임시 키를 정리합니다. 시스템 신뢰 저장소는 바꾸지 않습니다.

직접 설정할 때는 루프백에만 공개한 임시 MongoDB 8.0 컨테이너를 사용합니다. 초기 관리자 이름을 `amber_admin`으로 설정하고 관리자와 조회 계정용 임시 비밀번호를 각각 `MONGO_INITDB_ROOT_PASSWORD`, `AMBER_TEST_MONGO_PASSWORD`로 지정합니다. 비어 있는 인스턴스에서 [테스트 데이터](../crates/dbui-driver/tests/fixtures/mongodb.js)를 두 변수가 지정된 컨테이너 안의 `mongosh`로 한 번 실행합니다. 이 스크립트는 `amber_workflows`에 컬렉션, 뷰, 인덱스를 만들고 해당 DB의 읽기 권한만 있는 `amber_reader` 계정을 추가합니다.

호스트에서 `AMBER_TEST_MONGO_PORT`와 `AMBER_TEST_MONGO_PASSWORD`를 지정한 뒤 실행합니다. TLS를 쓰려면 `localhost` 이름만 포함하는 서버 인증서를 만들고 `AMBER_TEST_MONGO_CA`에 전용 CA 파일 경로를 넣으세요. 이 변수가 없으면 이 테스트는 루프백에서 평문으로 접속합니다.

```sh
cargo test --locked --workspace --test mongodb -- --ignored
cargo test --locked --workspace mongodb_profile_browses -- --test-threads=1
```
