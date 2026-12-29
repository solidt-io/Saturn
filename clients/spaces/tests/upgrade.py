#!/usr/bin/env python3
"""Exercise a cold client upgrade and rollback on one disposable Spaces database."""

import argparse
import contextlib
import json
import re
import selectors
import subprocess
import tempfile
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener


def admin(binary, data, *args):
    return subprocess.check_output([binary, "--data", data, *args], text=True, timeout=10).strip()


@contextlib.contextmanager
def serve(binary, data, client):
    process = subprocess.Popen(
        [binary, "--data", data, "serve", "127.0.0.1:0"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(process.stderr, selectors.EVENT_READ)
            assert selector.select(10), "Timeout while opening the database"
            match = re.fullmatch(
                r"Spaces listening at (http://127\.0\.0\.1:\d+)", process.stderr.readline().strip()
            )
            assert match, "Expected a packaged server bound to an ephemeral loopback port"
        origin = match.group(1)
        http = build_opener(ProxyHandler({}))
        with http.open(origin, timeout=5) as response:
            html = response.read()
            assert client in html, "The executable embeds the wrong UI"
        try:
            http.open(origin + "/rpc", timeout=5)
        except HTTPError as error:
            assert error.code == 404
        else:
            raise AssertionError("Unexpected machine RPC route")

        def call(key, resource, action, *, expect=200, **args):
            request = Request(
                f"{origin}/hub/{resource}",
                data=json.dumps(dict(action=action, **args)).encode(),
                headers={"Content-Type": "application/json", "Authorization": "Bearer " + key},
            )
            try:
                response = http.open(request, timeout=5)
            except HTTPError as error:
                response = error
            with response:
                assert response.status == expect, (resource, action, response.status, expect)
                assert response.headers["Cache-Control"] == "no-store"
                return json.load(response) if expect == 200 else None

        yield call
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        process.stderr.close()


def exercise(legacy, rune, data):
    admin(legacy, data, "init", "Orbit")
    alice = admin(legacy, data, "invite", "Alice")
    bob = admin(legacy, data, "invite", "Bob")
    old = b'<div id="root"'
    new = b'<canvas id="saturn-spaces"'
    with serve(legacy, data, old) as api:
        issue = {
            "id": 0,
            "version": 0,
            "title": "Publish",
            "body": "A plan",
            "stage": "ready",
            "labels": ["v1"],
            "assignee": "Bob",
        }
        task = api(alice, "issues", "save", issue=issue)["issues"][0]
        api(alice, "issues", "comment", issue=task["id"], body="Review the guide")
        draft = {
            "id": 0,
            "version": 0,
            "title": "Guide",
            "body": "First draft",
            "task": str(task["id"]),
            "parent": None,
        }
        page = api(alice, "docs", "save", page=draft)["page"]
    assert admin(rune, data, "members").splitlines() == ["Alice", "Bob"]
    with serve(rune, data, new) as api:
        thread = api(bob, "issues", "thread", issue=task["id"])
        assert thread["organization"] == "Orbit" and thread["issues"] == [task]
        assert thread["comments"][0]["body"] == "Review the guide"
        assert api(bob, "docs", "read", id=page["id"])["page"] == page
        api(bob, "issues", "save", issue=dict(task, stage="doing"))
        edited = api(bob, "docs", "save", page=dict(page, body="Ready to publish"))["page"]
        assert edited["version"] == 2
        api(alice, "docs", "save", page=page, expect=409)
    admin(rune, data, "revoke", "Bob")
    assert admin(legacy, data, "members") == "Alice"
    with serve(legacy, data, old) as api:
        api(bob, "issues", "list", expect=401)
        api(bob, "docs", "read", id=page["id"], expect=401)
        thread = api(alice, "issues", "thread", issue=task["id"])
        current = thread["issues"][0]
        assert current["stage"] == "doing" and current["assignee"] == ""
        assert current["version"] == 3 and thread["comments"][0]["author"] == "Alice"
        doc = api(alice, "docs", "read", id=page["id"])
        assert doc["page"] == edited and edited["task"] == str(task["id"])
        assert [row["author"] for row in doc["history"]] == ["Bob", "Alice"]
        assert api(alice, "docs", "read", id=page["id"], version=1)["page"] == page
        revision = api(alice, "docs", "save", page=dict(edited, body="Published"))["page"]
    with serve(rune, data, new) as api:
        assert api(alice, "docs", "read", id=page["id"])["page"] == revision
        assert revision["version"] == 3
        api(bob, "issues", "list", expect=401)
    print(
        "PASS  Legacy → Rune → legacy → Rune preserves membership, issues, links, comments and revisions"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy", type=Path, required=True)
    parser.add_argument("--rune", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="spaces-upgrade-") as data:
        exercise(args.legacy.resolve(strict=True), args.rune.resolve(strict=True), data)
