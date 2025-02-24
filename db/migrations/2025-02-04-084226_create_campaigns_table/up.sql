CREATE TABLE campaigns (
    chain_id INTEGER NOT NULL,
    id INTEGER NOT NULL,
    brand VARCHAR(32) NOT NULL,
    "from" TIMESTAMP(0) NOT NULL,
    "to" TIMESTAMP(0) NOT NULL,
    updated_at TIMESTAMP(0),
    PRIMARY KEY (chain_id, id)
);