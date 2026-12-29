#!/usr/bin/env python3
"""A local CLI fixture for the daemon tests.

The fixture implements the two wire protocols that need interactive tool
decisions. It never evaluates commands, opens a socket or uses an account.
"""

import base64
import itertools
import json
import os
import signal
import sys
import time
import uuid
from pathlib import Path

ARGS = sys.argv[1:]
ROOT = Path(os.environ["CLAUDE_CONFIG_DIR"])
PID = os.getpid()
SEQ = itertools.count()
IMAGE = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="


def flag(name):
    return ARGS[ARGS.index(name) + 1] if name in ARGS else None


def output(**frame):
    print(json.dumps(frame), flush=True)


def log(path, **record):
    with path.open("a") as stream:
        stream.write(json.dumps(record) + "\n")


def prompt(parts):
    if isinstance(parts, str):
        return parts
    text = "\n".join(p["text"] for p in parts if p["type"] == "text")
    images = []
    for part in parts:
        if part["type"] == "image":
            image = part.get("source", part)
            mime = image.get("mimeType", image.get("media_type"))
            images.append(f"{mime} {len(base64.b64decode(image['data']))}b")
    return f"{text} [{', '.join(images)}]" if images else text


def transcript(session):
    path = ROOT / "projects" / "demo" / f"{session}.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    return path


def terminal():
    if "--saturn-access" in ARGS:
        (Path(os.environ["SATURN_HOME"]) / "state" / "pi-argv.json").write_text(json.dumps(ARGS))
        print("Pi terminal started", flush=True)
        signal.pause()
        return
    if "--acp-cli" in ARGS:
        print(f"fake cli on {flag('--resume')} resumed=true", flush=True)
        signal.pause()
        return
    session = flag("--session-id") or flag("--resume") or str(uuid.uuid4())
    index = ROOT / "sessions"
    index.mkdir(exist_ok=True)
    proc = Path("/proc/self/stat")
    if proc.is_file():
        ticks = proc.read_text().rsplit(")", 1)[1].split()[19]
        (index / f"{PID}.json").write_text(
            json.dumps({"pid": PID, "sessionId": session, "procStart": ticks})
        )
    if not flag("--session-id") and not flag("--resume"):
        path = transcript(session)
        log(path, type="user", uuid="u", message={"role": "user", "content": "hello from the cli"})
        log(
            path,
            type="assistant",
            uuid="a",
            message={
                "id": "m",
                "role": "assistant",
                "content": [{"type": "text", "text": "hi there"}],
            },
        )
    print(f"fake cli on {session} resumed={str('--resume' in ARGS).lower()}", flush=True)
    signal.pause()


def claude():
    path = transcript(flag("--session-id") or flag("--resume") or str(uuid.uuid4()))

    def emit(**message):
        log(path, **message)
        output(**message)

    def item(identifier, content, role="assistant"):
        emit(
            type=role,
            uuid=identifier,
            message={"role": role, "id": identifier, "content": [content]},
        )

    def result(identifier, text, failed=False):
        item(
            f"{identifier}-result",
            {"type": "tool_result", "tool_use_id": identifier, "content": text, "is_error": failed},
            role="user",
        )

    def reply(text):
        mid = f"m{PID}-{next(SEQ)}"
        output(
            type="stream_event",
            event={"type": "message_start", "message": {"id": mid, "usage": {"input_tokens": 900}}},
        )
        output(
            type="stream_event",
            event={
                "type": "content_block_start",
                "index": 0,
                "content_block": {"type": "text", "text": ""},
            },
        )
        for piece in (text[:3], text[3:]):
            output(
                type="stream_event",
                event={
                    "type": "content_block_delta",
                    "index": 0,
                    "delta": {"type": "text_delta", "text": piece},
                },
            )
        emit(
            type="assistant",
            uuid=f"a-{mid}",
            message={"role": "assistant", "id": mid, "content": [{"type": "text", "text": text}]},
        )
        usage = {
            "inputTokens": 40,
            "outputTokens": len(text),
            "cacheReadInputTokens": 1200,
            "cacheCreationInputTokens": 0,
            "costUSD": 0.01,
        }
        output(
            type="result",
            subtype="success",
            is_error=False,
            result=text,
            modelUsage={"fake": {"contextWindow": 1000}},
            model_usage_since_last_result={flag("--model") or "demo": usage},
        )
        if "--prompt-suggestions" in ARGS:
            output(type="prompt_suggestion", suggestion="Run the tests")

    for line in sys.stdin:
        frame = json.loads(line)
        if frame["type"] == "control_request":
            if frame["request"]["subtype"] == "get_settings":
                output(
                    type="control_response",
                    response={
                        "subtype": "success",
                        "request_id": frame["request_id"],
                        "response": {
                            "applied": {
                                "model": "claude-opus-5-5",
                                "effort": flag("--effort") or "medium",
                            }
                        },
                    },
                )
            continue
        if frame["type"] == "control_response":
            answer = frame["response"]
            decision = answer["response"]
            allowed = decision.get("behavior") == "allow"
            if answer["request_id"] != "form":
                reply("ran it" if allowed else "declined")
            elif not allowed:
                reply("skipped")
            else:
                values = decision["updatedInput"]["answers"]
                summary = ", ".join(f'"{key}"="{value}"' for key, value in values.items())
                output(
                    type="user",
                    message={
                        "role": "user",
                        "content": [
                            {
                                "type": "tool_result",
                                "tool_use_id": "ask",
                                "content": f"Your questions have been answered: {summary}.",
                            }
                        ],
                    },
                )
                reply(f"answered {summary}")
            continue
        if frame["type"] != "user":
            continue
        content = frame["message"]["content"]
        log(
            path,
            type="user",
            uuid=f"u{PID}-{next(SEQ)}",
            message={"role": "user", "content": content},
        )
        text = prompt(content)
        if text == "simulate quota":
            output(
                type="result",
                subtype="error_during_execution",
                is_error=True,
                result="You have hit your usage limit",
            )
        elif text == "keep working":
            output(
                type="stream_event",
                event={"type": "message_start", "message": {"id": f"busy{PID}"}},
            )
        elif text == "wake up":
            reply("on it")
            time.sleep(0.25)
            output(type="system", subtype="background_tasks_changed", tasks=[])
            output(
                type="stream_event",
                event={"type": "message_start", "message": {"id": f"busy{PID}"}},
            )
            time.sleep(0.25)
            reply("the command ended")
        elif text == "Scroll history fixture":
            for index in range(240):
                item(f"history-{index}", {"type": "text", "text": f"History row #{index}."})
            reply("Reached the end of history.")
        elif text == "Review the release notes":
            item("progress", {"type": "text", "text": "Checking the changelog."})
            item("read-notes", {
                "type": "tool_use",
                "id": "notes",
                "name": "Read",
                "input": {"file_path": "CHANGELOG.md"},
            })
            result("notes", "1→Release notes\n2→Another entry")
            reply("The release notes are up to date.")
        elif text == "do the steps":
            # Never run the commands. The test only needs streaming tool data.
            for index, command in enumerate(("pwd", "cat missing", "sleep 1")):
                identifier = f"step-{index}"
                item(f"call-{index}", {
                    "type": "tool_use",
                    "id": identifier,
                    "name": "Bash",
                    "input": {"command": command},
                })
                if index == 2:
                    time.sleep(2.5)
                result(identifier, f"output of {command}", failed=index == 1)
            reply("all steps done")
        elif text.startswith("picture"):
            tool = {
                "type": "tool_use",
                "id": "read",
                "name": "Read",
                "input": {"file_path": "shot.png"},
            }
            image = {
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": IMAGE},
            }
            emit(
                type="assistant",
                uuid="image",
                message={"role": "assistant", "id": "img-call", "content": [tool]},
            )
            emit(
                type="user",
                uuid="result",
                message={
                    "role": "user",
                    "content": [{"type": "tool_result", "tool_use_id": "read", "content": [image]}],
                },
            )
            output(type="system", subtype="background_tasks_changed", tasks=[{"id": "b1"}])
            reply("Here it is: ![the shot](shot.png)")
        elif text.endswith("question"):
            questions = [
                {
                    "question": "Which color?",
                    "header": "Color",
                    "multiSelect": False,
                    "options": [
                        {"label": "Red", "description": "warm"},
                        {"label": "Blue", "description": "cold"},
                    ],
                },
                {
                    "question": "Your GitHub token?",
                    "header": "Token",
                    "multiSelect": False,
                    "options": [],
                },
            ]
            form = {"questions": questions}
            output(
                type="assistant",
                message={
                    "role": "assistant",
                    "id": "ask",
                    "content": [
                        {"type": "tool_use", "id": "ask", "name": "AskUserQuestion", "input": form}
                    ],
                },
            )
            output(
                type="control_request",
                request_id="form",
                request={
                    "subtype": "can_use_tool",
                    "tool_name": "AskUserQuestion",
                    "input": form,
                    "requires_user_interaction": True,
                },
            )
        elif text == "use a tool" or text == "tool" or text.startswith("tool "):
            output(
                type="control_request",
                request_id="approve",
                request={
                    "subtype": "can_use_tool",
                    "tool_name": "Bash",
                    "input": {"command": "touch x"},
                },
            )
        else:
            reply(f"echo: {text}")


def acp():
    options = {
        "configOptions": [
            {
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "m1",
                "options": [{"value": model, "name": model.upper()} for model in ["m1", "m2"]],
            }
        ]
    }

    def send(**frame):
        output(jsonrpc="2.0", **frame)

    def update(change):
        send(method="session/update", params={"sessionId": session, "update": change})

    def push(change):
        state["history"].append(change)
        update(change)

    signed_in = False
    for line in sys.stdin:
        frame = json.loads(line)
        op = frame.get("method")
        args = frame.get("params", {})
        key = frame.get("id")
        if op == "initialize":
            send(
                id=key,
                result={
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": True,
                        "promptCapabilities": {"image": "--images" in ARGS},
                    },
                    "authMethods": [{"id": "cached", "name": "Cached"}],
                },
            )
        elif op == "authenticate":
            signed_in = args["methodId"] == "cached"
            send(id=key, result={})
        elif not signed_in:
            send(id=key, error={"code": -32000, "message": "Authentication required"})
        elif op in ("session/new", "session/load"):
            session = args.get("sessionId", str(uuid.uuid4()))
            file = ROOT / f"{session}.json"
            if op == "session/load":
                state = json.loads(file.read_text())
                for change in state["history"]:
                    update(change)
            else:
                state = {
                    "model": "m1",
                    "history": [],
                    "mcp": [m["name"] for m in args.get("mcpServers", [])],
                }
                file.write_text(json.dumps(state))
            send(id=key, result={"sessionId": session, **options})
        elif op == "session/set_config_option":
            state["model"] = args["value"]
            file.write_text(json.dumps(state))
            send(id=key, result={})
        elif op == "session/prompt":
            blocks = args["prompt"]
            for block in blocks:
                push({"sessionUpdate": "user_message_chunk", "content": block})
            text = prompt(blocks)
            if text == "use a tool":
                tool = {
                    "toolCallId": "t1",
                    "title": "touch x",
                    "kind": "execute",
                    "status": "pending",
                    "rawInput": {"command": "touch x"},
                }
                push({"sessionUpdate": "tool_call", **tool})
                actions = [
                    {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "always", "name": "Always", "kind": "allow_always"},
                    {"optionId": "no", "name": "Deny", "kind": "reject_once"},
                ]
                send(
                    id=1000,
                    method="session/request_permission",
                    params={
                        "sessionId": session,
                        "toolCall": {"toolCallId": "t1"},
                        "options": actions,
                    },
                )
                answer = json.loads(next(sys.stdin))["result"]["outcome"].get("optionId", "no")
                push(
                    {
                        "sessionUpdate": "tool_call_update",
                        "toolCallId": "t1",
                        "status": "failed" if answer == "no" else "completed",
                    }
                )
                reply = "declined" if answer == "no" else f"ran it ({answer})"
            elif text == "which mcp":
                reply = "mcp: " + ",".join(state["mcp"])
            elif any(part["type"] == "image" for part in blocks):
                reply = "echo: " + text
            else:
                reply = f"echo: {text} ({state['model']})"
            for piece in [reply[:3], reply[3:]]:
                push(
                    {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": piece},
                    }
                )
            file.write_text(json.dumps(state))
            send(id=key, result={"stopReason": "end_turn"})
        elif key is not None:
            send(id=key, error={"code": -32601, "message": "Unsupported fixture method"})


if __name__ == "__main__":
    if "--acp" in ARGS:
        acp()
    elif "--input-format" in ARGS:
        claude()
    else:
        terminal()
