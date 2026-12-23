-- Lagoon Coffee is fictional. Build a new, empty file from the repository root:
--   sqlite3 -bail lagoon.sqlite < docs/sample/lagoon.sql
-- Prices are whole Korean won. Sales exclude refunded and cancelled orders.
PRAGMA foreign_keys = ON;
BEGIN;

CREATE TABLE stores (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    city        TEXT NOT NULL,
    opened_on   TEXT NOT NULL
);

CREATE TABLE products (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    name_ko     TEXT NOT NULL,
    category    TEXT NOT NULL,
    price_krw   INTEGER NOT NULL CHECK (price_krw > 0),
    stock       INTEGER NOT NULL CHECK (stock >= 0)
);

CREATE TABLE customers (
    id          INTEGER PRIMARY KEY,
    nickname    TEXT NOT NULL UNIQUE,
    tier        TEXT NOT NULL,
    joined_on   TEXT NOT NULL
);

CREATE TABLE orders (
    id          INTEGER PRIMARY KEY,
    ordered_at  TEXT NOT NULL,
    store_id    INTEGER NOT NULL REFERENCES stores(id),
    customer_id INTEGER REFERENCES customers(id),
    status      TEXT NOT NULL CHECK (status IN ('paid', 'refunded', 'cancelled'))
);

CREATE TABLE order_items (
    order_id       INTEGER NOT NULL REFERENCES orders(id),
    product_id     INTEGER NOT NULL REFERENCES products(id),
    quantity       INTEGER NOT NULL CHECK (quantity > 0),
    unit_price_krw INTEGER NOT NULL CHECK (unit_price_krw > 0),
    PRIMARY KEY (order_id, product_id)
);

INSERT INTO stores VALUES
    (1,  'Seongsu',   '서울', '2023-04-03'),
    (2,  'Yeonnam',   '서울', '2023-10-10'),
    (3,  'Haeundae',  '부산', '2024-01-15'),
    (4,  'Jeju Port', '제주', '2024-03-22'),
    (5,  'Songdo',    '인천', '2024-06-01'),
    (6,  'Gwangalli', '부산', '2024-09-16'),
    (7,  'Hannam',    '서울', '2025-02-12'),
    (8,  'Anmok',     '강릉', '2025-06-17'),
    (9,  'Pangyo',    '성남', '2025-09-05'),
    (10, 'Aewol',     '제주', '2026-04-28');

INSERT INTO products VALUES
    (1,  'Lagoon Latte',   '라군 라테',      'Coffee',  5800, 42),
    (2,  'Cold Brew',      '콜드 브루',      'Coffee',  5200, 36),
    (3,  'Jeju Matcha',    '제주 말차',      'Tea',     6300, 18),
    (4,  'Salt Bread',     '소금빵',         'Bakery',  3200, 24),
    (5,  'Honey Flat',     '허니 플랫',      'Coffee',  5600, 31),
    (6,  'Yuzu Sparkle',   '유자 에이드',    'Soda',    6100, 27),
    (7,  'Drip Bag Set',   '드립백 세트',    'Beans',  14500, 12),
    (8,  'Cocoa Scone',    '초코 스콘',      'Bakery',  4100, 15),
    (9,  'Americano',      '아메리카노',     'Coffee',  4500, 64),
    (10, 'Peach Iced Tea', '복숭아 아이스티', 'Tea',     5100, 22),
    (11, 'Vanilla Latte',  '바닐라 라테',    'Coffee',  5700, 33),
    (12, 'Butter Cookie',  '버터 쿠키',      'Bakery',  2800, 49),
    (13, 'Seaside Blend',  '바다 블렌드',    'Beans',  18000,  8),
    (14, 'Earl Grey',      '얼 그레이',      'Tea',     4900, 41),
    (15, 'Mint Lime',      '민트 라임',      'Soda',    5900, 19),
    (16, 'Cinnamon Roll',  '시나몬 롤',      'Bakery',  4600, 11),
    (17, 'Espresso',       '에스프레소',     'Coffee',  3800, 57),
    (18, 'Carrot Cake',    '당근 케이크',    'Bakery',  6800,  0),
    (19, 'Oat Latte',      '오트 라테',      'Coffee',  6000, 38),
    (20, 'Lemon Tart',     '레몬 타르트',    'Bakery',  5400, 14);

-- Anonymous customer handles, plus walk-in orders with a NULL customer_id.
WITH RECURSIVE members(n) AS (
    VALUES (1) UNION ALL SELECT n + 1 FROM members WHERE n < 120
)
INSERT INTO customers
SELECT n, printf('guest_%03d', n),
       CASE WHEN n % 9 = 0 THEN 'Gold' WHEN n % 3 = 0 THEN 'Silver' ELSE 'Blue' END,
       date('2025-01-01', printf('+%d days', n * 37 % 600))
FROM members;

-- Eight orders per day for 90 days. Use fixed dates and no random() so the
-- README query and the second page of the orders grid are reproducible.
WITH RECURSIVE tickets(n) AS (
    VALUES (1) UNION ALL SELECT n + 1 FROM tickets WHERE n < 720
)
INSERT INTO orders
SELECT n, datetime('2026-09-01 08:00', printf('+%d days', (n - 1) / 8),
                   printf('+%d minutes', (n - 1) % 8 * 90 + n * 17 % 60)),
       1 + (n * 13 + n / 7) % 10,
       CASE WHEN n % 5 <> 0 THEN 1 + (n * 23 + n / 11) % 120 END,
       CASE WHEN n % 19 = 0 THEN 'cancelled' WHEN n % 13 = 0 THEN 'refunded' ELSE 'paid' END
FROM tickets;

-- Snapshot each sale price so editing a product never rewrites past revenue.
WITH lines(n) AS (VALUES (0), (1), (2))
INSERT INTO order_items
SELECT o.id, p.id, 1 + (o.id / 3 + lines.n) % 3, p.price_krw
FROM orders AS o
JOIN lines ON lines.n <= o.id % 3
JOIN products AS p ON p.id = 1 + (o.id * 7 + o.id / 11 + lines.n * 9) % 20
ORDER BY o.id, p.id;

CREATE INDEX orders_by_store ON orders(store_id, ordered_at);
CREATE INDEX orders_by_customer ON orders(customer_id);
CREATE INDEX items_by_product ON order_items(product_id);

CREATE VIEW order_totals AS
SELECT o.id AS order_id, o.ordered_at, s.name AS store, s.city, c.nickname,
       o.status, sum(i.quantity) AS units, sum(i.quantity * i.unit_price_krw) AS total_krw
FROM orders AS o
JOIN stores AS s ON s.id = o.store_id
LEFT JOIN customers AS c ON c.id = o.customer_id
JOIN order_items AS i ON i.order_id = o.id
GROUP BY o.id;

CREATE VIEW product_sales AS
SELECT p.name, p.name_ko, p.category, sum(i.quantity) AS units,
       sum(i.quantity * i.unit_price_krw) AS revenue_krw
FROM order_items AS i
JOIN orders AS o ON o.id = i.order_id
JOIN products AS p ON p.id = i.product_id
WHERE o.status = 'paid'
GROUP BY p.id;

COMMIT;
