CREATE TABLE amm_pool_positions (
    campaign_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    owner BYTEA NOT NULL,
    lower_tick INTEGER NOT NULL,
    upper_tick INTEGER NOT NULL,
    liquidity NUMERIC NOT NULL,
    PRIMARY KEY (campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id) REFERENCES campaigns(id)
);