CREATE TABLE stability_pool_targets (
    campaign_id INTEGER NOT NULL,
    collateral_address BYTEA NOT NULL,
    PRIMARY KEY (campaign_id),
    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id) REFERENCES campaigns(id)
);