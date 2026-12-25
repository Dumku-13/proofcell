# DEVELOPMENT ONLY: made up for the mock server.
import sqlite3


def connect():
    return sqlite3.connect(":memory:")
