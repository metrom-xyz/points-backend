CREATE TABLE campaigns (
    id INTEGER NOT NULL PRIMARY KEY,
    "type" INTEGER NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    collateral_address BYTEA NOT NULL,
    multiplier DOUBLE PRECISION NOT NULL,
    interval_seconds INTEGER NOT NULL,
    updated_at TIMESTAMP(0)
);