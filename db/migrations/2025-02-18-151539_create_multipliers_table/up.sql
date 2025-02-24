CREATE TABLE multipliers (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    interval_seconds INTEGER NOT NULL,
    factor DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);