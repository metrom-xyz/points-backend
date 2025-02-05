CREATE TABLE amm_pools (
    campaign_id INTEGER NOT NULL,
    token0_decimals INTEGER NOT NULL,
    token1_decimals INTEGER NOT NULL,
    tick INTEGER NOT NULL,
    PRIMARY KEY (campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id) REFERENCES campaigns(id)
);