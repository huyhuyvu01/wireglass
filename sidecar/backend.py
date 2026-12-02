"""Local stdio entry point. Protocol diagnostics go to stderr."""

import argparse
import asyncio
import logging
import sys

from wire import MAX_CLIPBOARD, read_message, write_message

log = logging.getLogger(__name__)
INPUT_COMMANDS = {"touch", "rotate", "swipe", "pinch", "keyboard", "select_all", "back", "home", "app_switcher", "power"}
CLIPBOARD_COMMANDS = {"clipboard_read": "copy", "clipboard_write": "paste"}


async def run(source, target, demo, device=None):
    output = asyncio.Queue(maxsize=3)

    async def send(kind, payload=b"", **fields):
        await output.put(({"type": kind, **fields}, payload))

    async def writer():
        while True:
            header, payload = await output.get()
            await asyncio.to_thread(write_message, target, header, payload)
            output.task_done()

    async def commands():
        while message := await asyncio.to_thread(read_message, source):
            header, payload = message
            op, session = header.get("type"), header.get("session")
            try:
                if type(session) is not int or not 0 < session <= 0xFFFFFFFF:
                    raise ValueError("expected a positive session ID")
                if not isinstance(op, str):
                    raise ValueError("unknown command")
                if op in CLIPBOARD_COMMANDS:
                    request = header["request"]
                    if type(request) is not int or not 0 < request <= 0xFFFFFFFFFFFFFFFF:
                        raise ValueError("expected a positive clipboard request ID")
                    if type(header[CLIPBOARD_COMMANDS[op]]) is not bool:
                        raise ValueError("expected a boolean clipboard action")
                elif op not in INPUT_COMMANDS and op not in ("start", "stop"):
                    raise ValueError("unknown command")
                if op == "clipboard_write":
                    if not 0 < len(payload) <= MAX_CLIPBOARD:
                        raise ValueError("clipboard text must be between 1 byte and 1 MiB")
                    header["text"] = payload.decode("utf-8")
                elif payload:
                    raise ValueError("unexpected command payload")
                await backend.command(header)
            except (KeyError, TypeError, ValueError) as exc:
                await send("error", session=session, stage="protocol", code="bad_command", message=str(exc))
            except Exception as exc:
                await send("error", session=session,
                           stage="input" if op in INPUT_COMMANDS else "setup",
                           code=getattr(exc, "code", "device_request_failed"),
                           message=str(exc) or type(exc).__name__)

    if demo:
        from demo import DemoBackend
        backend = DemoBackend(send)
    else:
        try:
            from usb import UsbBackend
        except ImportError as exc:
            write_message(target, {"type": "hello", "backend": "python"})
            write_message(target, {"type": "error", "stage": "backend", "code": "dependency",
                                   "message": f"Install the Python dependencies from requirements.txt. {exc}"})
            return
        backend = UsbBackend(send, device=device)

    await send("hello", backend="demo" if demo else "python")
    transmit = asyncio.create_task(writer())
    discovery = asyncio.create_task(backend.discover())
    receive = asyncio.create_task(commands())
    try:
        done, _ = await asyncio.wait(
            (transmit, discovery, receive), return_when=asyncio.FIRST_COMPLETED
        )
        for task in done:
            await task
    finally:
        discovery.cancel()
        await asyncio.gather(discovery, return_exceptions=True)
        await backend.stop()
        transmit.cancel()
        receive.cancel()
        await asyncio.gather(transmit, receive, return_exceptions=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--demo", action="store_true")
    parser.add_argument("--device")
    options = parser.parse_args()
    binary_stdout = sys.stdout.buffer
    sys.stdout = sys.stderr
    logging.basicConfig(level=logging.WARNING, format="%(levelname)s %(name)s %(message)s")
    try:
        asyncio.run(run(sys.stdin.buffer, binary_stdout, options.demo, options.device))
    except (BrokenPipeError, KeyboardInterrupt):
        pass
