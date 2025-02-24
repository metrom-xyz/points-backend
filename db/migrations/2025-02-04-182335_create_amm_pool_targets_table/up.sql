CREATE TABLE amm_pool_targets (
    chain_id INTEGER NOT NULL,
    campaign_id INTEGER NOT NULL,
    brand VARCHAR(32) NOT NULL,
    pool_address BYTEA NOT NULL,
    PRIMARY KEY (chain_id, campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (chain_id, campaign_id) REFERENCES campaigns(chain_id, id)
);