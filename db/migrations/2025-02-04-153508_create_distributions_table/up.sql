CREATE TABLE distributions (
    campaign_id INTEGER NOT NULL,
    account BYTEA NOT NULL,
    amount DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (campaign_id, account),
    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id) REFERENCES campaigns(id)
);