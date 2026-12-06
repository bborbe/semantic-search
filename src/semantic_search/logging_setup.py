"""Logging configuration."""

import logging
import logging.handlers
import os
import sys

# Size bound for LOG_FILE: an always-on daemon must not grow its log unbounded.
LOG_FILE_MAX_BYTES = 50 * 1024 * 1024
LOG_FILE_BACKUP_COUNT = 3

_FORMAT = "%(asctime)s %(levelname)-8s [%(name)s:%(lineno)d] %(message)s"
_DATEFMT = "%Y-%m-%d %H:%M:%S"


def configure_logging(level: str = "INFO", log_file: str | None = None) -> None:
    """Configure application logging.

    Args:
        level: Log level (DEBUG, INFO, WARNING, ERROR, CRITICAL)
        log_file: Optional path to a size-rotated log file. Defaults to the
            LOG_FILE environment variable; when unset, logs go to stderr.
    """
    log_level = getattr(logging, level.upper(), logging.INFO)
    log_file = log_file or os.environ.get("LOG_FILE") or None

    if log_file:
        os.makedirs(os.path.dirname(os.path.abspath(os.path.expanduser(log_file))), exist_ok=True)
        handler: logging.Handler = logging.handlers.RotatingFileHandler(
            os.path.expanduser(log_file),
            maxBytes=LOG_FILE_MAX_BYTES,
            backupCount=LOG_FILE_BACKUP_COUNT,
        )
        handler.setFormatter(logging.Formatter(_FORMAT, datefmt=_DATEFMT))
        logging.basicConfig(level=log_level, handlers=[handler])
        return

    logging.basicConfig(
        format=_FORMAT,
        level=log_level,
        datefmt=_DATEFMT,
        stream=sys.stderr,
    )
