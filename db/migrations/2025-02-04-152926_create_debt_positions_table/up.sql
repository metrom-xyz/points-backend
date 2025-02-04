CREATE TABLE debt_positions (
    campaign_id INTEGER NOT NULL,
    id BYTEA NOT NULL,
    "owner" BYTEA NOT NULL,
    debt DOUBLE PRECISION NOT NULL,
    PRIMARY KEY (campaign_id, id),
    CONSTRAINT fk_campaign FOREIGN KEY (campaign_id) REFERENCES campaigns(id)
);