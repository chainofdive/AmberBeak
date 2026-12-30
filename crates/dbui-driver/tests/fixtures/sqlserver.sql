-- Only on a disposable instance. Create a login named amber_reader with a
-- temporary password first. This script grants read-only access to the fixture.
CREATE DATABASE amber_workflows;
GO
USE amber_workflows;
GO
CREATE USER amber_reader FOR LOGIN amber_reader;
ALTER ROLE db_datareader ADD MEMBER amber_reader;
CREATE TABLE dbo.customers (id int PRIMARY KEY, nickname nvarchar(50) NULL);
CREATE TABLE dbo.orders (
  id int PRIMARY KEY,
  customer_id int REFERENCES dbo.customers(id),
  paid bit DEFAULT 1,
  amount decimal(30,5),
  created_at datetime2,
  comment nvarchar(80),
  payload varbinary(16)
);
CREATE INDEX ix_customer ON dbo.orders(customer_id);
INSERT INTO dbo.customers VALUES (1,N'첫 고객'), (2,NULL);
INSERT INTO dbo.orders VALUES
 (1,1,1,12345678901234567890.01234,'2026-01-02T04:05:06.1234567',N'가나다☀️🍊',0x00ff),
 (2,2,0,0,NULL,NULL,NULL),
 (3,1,1,55.12,NULL,N'김',NULL);
GO
CREATE VIEW dbo.v_orders AS SELECT id,paid,amount FROM dbo.orders;
GO
