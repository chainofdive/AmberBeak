# 샘플 주문으로 새 기능 확인하기

AmberBeak 0.6.0 이상에서 사용할 수 있습니다. 이 저장소의 루트에서 아래 명령을 실행하세요. 이미 0.6.0 공식 배포판을 설치했다면 Python 3으로 데모를 바로 열 수 있습니다.

```sh
python3 scripts/demo-workflows.py --app "$HOME/Applications/AmberBeak.app"
```

모든 사용자용 폴더에 설치했다면 경로를 `/Applications/AmberBeak.app`으로 바꾸세요. 소스에서 별도 앱을 빌드하려면 아래 명령을 사용합니다.

```sh
make bundle APP=build/previews/workflows/AmberBeak.app
python3 scripts/demo-workflows.py
```

[실행 스크립트](../scripts/demo-workflows.py)가 [라군 커피](sample/lagoon.sql) 사본 두 개와 설정을 `build/previews/workflows/lagoon`에 만듭니다. Mac 기본 설정과 키체인 이름 공간은 분리됩니다. 두 연결은 읽기 전용이고 재실행하면 이전 탭을 복원합니다. 예제에 쓰는 매장, 고객, 주문은 모두 가상입니다.

## 1. API 응답이 달라졌다면 어떤 행이 바뀌었을까?

1. **Lagoon Dev**의 첫 번째 SQL 탭에서 **⌘↵**를 누릅니다. 제주 말차의 재고는 18개입니다.
2. **Compare**에서 키 열로 `id`만 선택하고 **Set baseline**을 누릅니다.
3. 같은 탭의 내용을 아래 SQL로 바꾸고 **⌘↵**를 누릅니다. 원본 DB를 수정하지 않고 입고된 상태를 재현합니다.

```sql
SELECT id, name_ko,
       stock + CASE WHEN id = 3 THEN 12 ELSE 0 END AS stock
FROM products
ORDER BY id;
```

4. 제주 말차의 `stock` 셀과 **View changes**에서 18 → 30을 확인합니다. **Reset**으로 기준 결과를 지웁니다.

실제 API를 확인할 때는 같은 쿼리를 다시 실행하거나 테이블을 **⌘R**로 새로고침하세요. 페이지에 보이지 않게 된 행은 다음 페이지로 밀렸을 수도 있습니다. 키 열은 중복과 NULL 없이 각 행을 식별해야 합니다. 주문 상세처럼 열 하나로 구별할 수 없는 경우 `order_id`와 `product_id`를 함께 고르세요.

## 2. 두 환경을 나란히 보기

**Lagoon Dev**에서 `products`를 연 다음 **Split**을 누릅니다. 옆 패널의 **Focus**를 누른 뒤 왼쪽에서 **Lagoon Stage**를 선택하고 `products`를 엽니다. **Development**의 제주 말차 재고는 18개, **Staging**은 30개입니다. 실행과 편집은 포커스를 가진 쪽에만 적용됩니다. 두 환경을 확인한 후 **Unsplit**을 누르면 탭은 그대로 남습니다.

## 3. 주문과 고객을 외래 키로 잇기

두 번째 SQL 탭에서 아래 문장 마지막에 공백을 하나 입력하거나 **Ctrl+Space**를 누릅니다. **Tab**으로 추천 조건을 넣고 **⌘↵**로 실행하세요.

```sql
SELECT o.id, c.nickname, o.status
FROM orders o
JOIN customers c ON
```

`o.customer_id`와 `c.id`를 잇는 조건이 들어갑니다. 스키마가 모호하거나 단일 열 외래 키가 없는 경우에는 추천하지 않습니다.

## 4. 다시 실행하지 않고 결과 보기

방금 실행한 결과의 **Snapshot → Save locally**를 선택합니다. 앱을 닫고 위의 Python 명령을 다시 실행하면 저장 시각이 표시된 이전 결과를 볼 수 있습니다. 서버의 현재 상태를 확인하려면 다시 실행하세요. **Remove file**로 파일을 삭제할 수 있습니다.

스냅샷은 암호화하지 않은 파일입니다. 민감한 결과에는 사용하지 마세요. Production 연결, 임시 파일 연결, MongoDB, Redis 및 고정한 결과 탭에서는 저장할 수 없습니다. 설정에서 세션 복원이 켜져 있어야 합니다.

## 5. CSV, TSV, Excel과 API 응답을 SQL로 대조하기

**⌘O**를 누르고 샘플 설정 폴더의 `inventory.csv`와 `incoming.tsv`를 함께 선택한 뒤 **SQL**에서 아래 문장을 실행합니다. UTF-8 파일의 상품 코드 `003`에서 앞의 0이 유지되고 입고 후 재고는 30이 됩니다.

```sql
SELECT i.sku, i.name, i.stock + n.qty AS after_delivery
FROM inventory AS i
JOIN incoming AS n ON i.sku = n.sku
ORDER BY i.sku;
```

Excel `.xlsx`도 같은 방법으로 열 수 있습니다. 보이는 시트마다 테이블이 하나씩 생깁니다. 첫 행은 열 이름이고 수식은 마지막으로 저장된 값만 읽습니다. 임시 연결을 닫거나 앱을 정상 종료하면 변환된 SQLite 파일이 정리됩니다. 임시 연결을 보고 있을 때 앱을 종료하면 다음 시작 시 저장된 연결 탭만 복원합니다. 다른 서버로 자동 접속하지 않으므로 연결 목록에서 작업할 환경을 선택하세요.

API의 JSON 응답을 대조하려면 **⌘O**로 `inventory.csv`와 `delivery.json`을 함께 엽니다. 아래 SQL은 입고된 매장과 입고 후 재고를 보여줍니다. 첫 행은 `003`, 성수점, 30입니다.

```sql
SELECT i.sku, json_extract(d.receipt, '$.store') AS store,
       i.stock + json_extract(d.receipt, '$.qty') AS after_delivery
FROM inventory i JOIN delivery d USING (sku);
```

- UTF-8 `.json`에는 객체 하나 또는 객체 배열을 넣습니다. `.jsonl`과 `.ndjson`은 빈 줄을 건너뛰고 줄마다 객체 하나를 읽습니다.
- 최상위 키를 처음 나타난 순서대로 열로 만들고 누락된 값과 `null`은 SQL의 NULL로 표시합니다. 객체 하나에 같은 최상위 키가 두 번 나오면 열기를 중단합니다. 중첩된 객체와 배열은 JSON 텍스트로 남습니다.
- 문자열은 그대로, 불리언은 1과 0으로, 부호 있는 64비트 범위를 벗어나는 정수는 텍스트로 읽습니다. 소수점이나 지수 표기가 있는 숫자는 부동소수점 근삿값이므로 정확한 자릿수가 필요한 값은 문자열로 보관하세요.
- 한 번에 총 32 MiB, 표 64개, 표당 열 512개, 전체 100만 셀까지 열 수 있습니다. 뒤에 등장한 키로 인해 늘어난 빈 열도 셀 수에 포함합니다.

## 6. MCP로 필요한 열만 읽기

기본 `mcp`는 DB 데이터에 접근하지 않습니다. 샘플 설정을 쓰는 별도 프로세스에서 아래처럼 허용 대상과 열을 지정하면 `read_schema`와 `select_rows`가 추가됩니다. 이 명령은 표준 입출력으로 JSON-RPC 요청을 기다리므로 MCP 호스트에서 실행하세요.

```sh
AMBERBEAK_CONFIG_DIR="$PWD/build/previews/workflows/lagoon" \
  build/previews/workflows/AmberBeak.app/Contents/Helpers/amberbeak \
  mcp --read-connection "Lagoon Dev" --read-table main.products:id,name_ko,stock
```

`select_rows`에 보낼 인수의 예입니다.

```json
{"table":"main.products","columns":["name_ko","stock"],"filter":{"column":"id","equals":3}}
```

허용한 열은 반복 호출로 전체 행을 읽을 수 있습니다. 신뢰할 수 있는 호스트와 최소 권한의 조회 전용 계정을 사용하세요. 요청 범위와 제한은 [CLI 안내](CLI.md#optional-local-mcp-server)를 참고하세요.

## 7. 실행 계획에서 행 수 차이 찾기

**Query → Explain Query**(⌘⌥E)는 추정 계획을 요청합니다. 실제로 실행한 결과가 필요하면 직접 확인한 SQL을 **Run**으로 실행하세요. `EXPLAIN ANALYZE`는 대상 쿼리를 실행하므로 데이터가 변경되거나 서버에 부하를 줄 수 있습니다. 아래 예제는 별도 PostgreSQL 연결에서 가상의 정수 1,000개만 사용합니다. 라군 샘플 SQLite에서는 실행할 수 없습니다.

```sql
EXPLAIN (ANALYZE, TIMING OFF, SUMMARY OFF)
SELECT i FROM generate_series(1, 1000) AS g(i)
WHERE i % 2 = 1;
```

PostgreSQL 16.13에서 이 쿼리의 Function Scan은 5행을 예상하고 실제로 500행을 반환했습니다. **EST. ROWS** 열에는 5, 단계 이름 아래에는 실제 500행과 100배 차이가 표시됩니다. 서버 버전과 계획에 따라 추정치는 달라질 수 있습니다. **Show rows**에서 원본 계획을 확인합니다.

- PostgreSQL 텍스트·JSON, MySQL의 TREE, MariaDB의 `ANALYZE FORMAT=JSON`에 실제 행 수가 있을 때 표시합니다. [PostgreSQL](https://www.postgresql.org/docs/current/using-explain.html)과 [MariaDB](https://mariadb.com/docs/server/reference/sql-statements/administrative-sql-statements/analyze-and-explain-statements/analyze-format-json)의 반복 실행 통계는 1회 평균 행 수 기준으로 비교합니다.
- 비교한 두 수 중 큰 값이 10 이상이면서 작은 값의 10배 이상이면 강조합니다. 예를 들어 100행 예상에 0행 반환은 강조하고, 실제로 실행하지 않은 단계는 비교에서 제외합니다.
- 이 차이만으로 성능 문제를 단정할 수 없습니다. 상위 단계의 `LIMIT`가 충분한 행을 받아 하위 단계가 일찍 끝난 경우도 확인하세요.
