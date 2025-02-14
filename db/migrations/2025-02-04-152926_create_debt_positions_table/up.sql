CREATE TABLE debt_positions (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    debt DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);