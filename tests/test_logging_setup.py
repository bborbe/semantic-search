"""Tests for semantic_search.logging_setup."""

import logging
from pathlib import Path

import pytest

from semantic_search.logging_setup import configure_logging


class TestConfigureLoggingStream:
    """configure_logging must route log records to stderr, not stdout.

    The stdio MCP transport (`semantic-search-mcp serve`) uses stdout for
    JSON-RPC framing. Any log line on stdout corrupts the protocol channel
    and breaks the client connection. This test pins the stream choice.
    """

    def test_logger_writes_to_stderr_not_stdout(self, capsys: pytest.CaptureFixture[str]) -> None:
        """logger.error must appear on stderr and must NOT appear on stdout."""
        # basicConfig is idempotent: clear any handlers a prior test installed,
        # otherwise our configure_logging call is a no-op and the assertion
        # below would pass for the wrong reason.
        root = logging.getLogger()
        for handler in list(root.handlers):
            root.removeHandler(handler)

        configure_logging("INFO")

        logger = logging.getLogger("semantic_search.test_logging_setup")
        logger.error("test-msg-12345")

        # Flush all handlers so capsys sees the bytes.
        for handler in logging.getLogger().handlers:
            handler.flush()

        captured = capsys.readouterr()
        assert "test-msg-12345" in captured.err, (
            "logger output must be on stderr to avoid corrupting the "
            "stdio MCP JSON-RPC channel on stdout"
        )
        assert "test-msg-12345" not in captured.out, (
            "logger output leaked to stdout — would corrupt the stdio MCP "
            "protocol channel during `semantic-search-mcp serve`"
        )


class TestConfigureLoggingFile:
    """LOG_FILE routes logs to a size-rotated file."""

    def test_log_file_uses_rotating_handler(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        import logging.handlers

        from semantic_search import logging_setup

        root = logging.getLogger()
        saved = list(root.handlers)
        for handler in saved:
            root.removeHandler(handler)
        log_path = tmp_path / "sub" / "http.log"
        monkeypatch.setenv("LOG_FILE", str(log_path))
        try:
            configure_logging("INFO")
            handlers = [
                h for h in root.handlers if isinstance(h, logging.handlers.RotatingFileHandler)
            ]
            assert len(handlers) == 1
            assert handlers[0].maxBytes == logging_setup.LOG_FILE_MAX_BYTES
            assert handlers[0].backupCount == logging_setup.LOG_FILE_BACKUP_COUNT
            logging.getLogger("semantic_search.test").error("file-msg-6789")
            handlers[0].flush()
            assert "file-msg-6789" in log_path.read_text()
        finally:
            for handler in list(root.handlers):
                root.removeHandler(handler)
                handler.close()
            for handler in saved:
                root.addHandler(handler)
