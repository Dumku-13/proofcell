CREATE TABLE users (id serial PRIMARY KEY, name text NOT NULL, token text NOT NULL);
CREATE TABLE products (id serial PRIMARY KEY, name text NOT NULL, price integer NOT NULL);
INSERT INTO users (name, token) VALUES ('ada', 'token-ada'), ('linus', 'token-linus');
INSERT INTO products (name, price) VALUES ('keyboard', 49), ('monitor', 199);
