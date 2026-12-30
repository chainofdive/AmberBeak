# 데이터베이스 지원 범위와 우선순위

이 문서는 개발 브랜치 기준입니다. 0.5.5 배포판에서는 PostgreSQL, MySQL, SQLite, 단일 서버 Redis를 사용할 수 있습니다.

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

개발자 테스트는 루프백에서 실행하는 임시 서버와 전용 DB `amber_workflows`, 이 DB에만 생성·변경 권한이 있는 `amber_test` 로그인을 사용합니다. 포트와 임시 비밀번호를 `AMBER_TEST_MARIA_PORT`, `MARIADB_PASSWORD`로 설정하고 아래 명령을 실행합니다. 테스트는 고유한 이름의 테이블을 생성하고 정상 종료 시 삭제합니다.

```sh
cargo test --locked --workspace --test mariadb -- --ignored
```
