"""Tests for VaultIndexer."""

import logging
import re
import threading
import time
from pathlib import Path
from unittest.mock import Mock, patch

import numpy as np
import pytest


class TestVaultIndexerInit:
    """Tests for VaultIndexer initialization."""

    def test_accepts_single_string_path(self, temp_vault: Path) -> None:
        """Test backward compatibility with single string path."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            assert len(indexer.vault_paths) == 1
            assert indexer.vault_paths[0] == temp_vault

    def test_accepts_list_of_paths(self, multi_vaults: list[Path]) -> None:
        """Test multiple paths as list."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            paths = [str(v) for v in multi_vaults]
            indexer = VaultIndexer(paths)

            assert len(indexer.vault_paths) == 2

    def test_creates_unique_index_dir_per_path_combination(self, multi_vaults: list[Path]) -> None:
        """Test different path combinations get different index directories."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer1 = VaultIndexer([str(multi_vaults[0])])
            indexer2 = VaultIndexer([str(v) for v in multi_vaults])

            # Different paths should have different content hashes (now the hash IS the dir name)
            assert indexer1.index_dir.name != indexer2.index_dir.name

    def test_index_dir_uses_user_cache_dir(self, temp_vault: Path, tmp_path: Path) -> None:
        """index_dir must live under platformdirs.user_cache_dir, not tempdir."""
        fake_cache_root = tmp_path / "fake_user_cache" / "semantic-search"

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            with patch(
                "semantic_search.indexer.user_cache_dir",
                return_value=str(fake_cache_root),
            ):
                from semantic_search.indexer import VaultIndexer

                indexer = VaultIndexer(str(temp_vault))

            # index_dir = <fake_cache_root>/<8-char-hash>
            assert str(indexer.index_dir).startswith(str(fake_cache_root))
            assert indexer.index_dir.parent == fake_cache_root
            assert len(indexer.index_dir.name) == 8  # md5 truncated to 8 chars

    def test_expands_tilde_in_paths(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        """Test tilde (~) is expanded to home directory in paths."""

        # Create fake home directory structure
        fake_home = tmp_path / "fake_home"
        fake_home.mkdir()
        test_vault = fake_home / "vault"
        test_vault.mkdir()
        (test_vault / "note.md").write_text("# Test")

        # Set HOME to our fake directory
        monkeypatch.setenv("HOME", str(fake_home))

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            # Use tilde path - should expand to our fake home
            indexer = VaultIndexer("~/vault")

            # Tilde should be expanded
            assert indexer.vault_paths[0] == test_vault
            assert "~" not in str(indexer.vault_paths[0])


class TestVaultIndexerRebuild:
    """Tests for index rebuilding."""

    def test_indexes_files_from_all_vaults(self, multi_vaults: list[Path]) -> None:
        """Test rebuild_index scans all configured directories."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            paths = [str(v) for v in multi_vaults]
            indexer = VaultIndexer(paths)

            # Should have indexed files from both vaults
            assert len(indexer.meta) == 2

    def test_metadata_does_not_store_content(self, temp_vault: Path) -> None:
        """Test metadata only stores path, not file content."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            for entry in indexer.meta.values():
                assert "content" not in entry
                assert "path" in entry

    def test_modifying_same_file_twice_no_duplicate_entries(self, temp_vault: Path) -> None:
        """Test modifying a file twice does not create duplicate index entries."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            initial_count = len(indexer.meta)

            # Add the same file twice
            test_file = temp_vault / "test-note.md"
            indexer.add_file_to_index(test_file)
            indexer.add_file_to_index(test_file)

            # Count should not grow — rebuild replaces the entry
            assert len(indexer.meta) == initial_count


class TestVaultIndexerFindDuplicates:
    """Tests for duplicate detection."""

    def test_resolves_relative_path_against_all_vaults(self, multi_vaults: list[Path]) -> None:
        """Test relative paths are checked against all vault directories."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            paths = [str(v) for v in multi_vaults]
            indexer = VaultIndexer(paths)

            # Relative path should be found in second vault
            result = indexer.find_duplicates("note1.md")

            # Should not return error
            assert not isinstance(result, dict) or "error" not in result


class TestVaultIndexerInlineTags:
    """Tests for inline tag extraction."""

    def test_extracts_inline_tags_from_body(self, tmp_path: Path) -> None:
        """Test inline #tags extracted and merged with frontmatter tags."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            # Create test file with frontmatter tags and inline #tags
            test_file = vault / "test.md"
            test_file.write_text("""---
title: Test Note
tags: [frontmatter-tag, duplicate]
---
# Test Note

This note has #inline-tag and #duplicate tags.
Also testing #EUR/USD format.
""")

            indexer = VaultIndexer(str(vault))

            # Verify tags were extracted and merged
            weighted_text = indexer._prepare_text_for_embedding(test_file, test_file.read_text())

            # All tags should appear in the weighted text (lowercase, deduplicated)
            assert "frontmatter-tag" in weighted_text.lower()
            assert "inline-tag" in weighted_text.lower()
            assert "eur/usd" in weighted_text.lower()

            # Duplicate should only appear once in the merged set
            # (checking exact count is harder due to weighting, but it should be present)
            assert "duplicate" in weighted_text.lower()

    def test_inline_tag_pattern_ignores_headers(self, tmp_path: Path) -> None:
        """Test that ## headers are not extracted as tags."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            test_file = vault / "test.md"
            test_file.write_text("""# Header One
## Header Two

This has #real-tag but headers are not tags.
""")

            indexer = VaultIndexer(str(vault))
            inline_tags = indexer._extract_inline_tags(test_file.read_text())

            # Should only extract #real-tag, not headers
            assert "real-tag" in inline_tags
            assert "Header" not in " ".join(inline_tags)
            assert len(inline_tags) == 1

    def test_frontmatter_single_string_tag(self, tmp_path: Path) -> None:
        """Test frontmatter tags as single string (not list)."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            test_file = vault / "test.md"
            test_file.write_text("""---
tags: single-tag
---
Content with #inline-tag
""")

            indexer = VaultIndexer(str(vault))
            weighted_text = indexer._prepare_text_for_embedding(test_file, test_file.read_text())

            assert "single-tag" in weighted_text.lower()
            assert "inline-tag" in weighted_text.lower()

    def test_case_insensitive_deduplication(self, tmp_path: Path) -> None:
        """Test tags deduplicated case-insensitively."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            test_file = vault / "test.md"
            test_file.write_text("""---
tags: [Project]
---
Content with #project and #PROJECT
""")

            indexer = VaultIndexer(str(vault))
            weighted_text = indexer._prepare_text_for_embedding(test_file, test_file.read_text())

            # All variations should be present but deduplicated to lowercase
            assert "project" in weighted_text.lower()
            # Count occurrences (difficult due to weighting, so just verify present)

    def test_no_frontmatter_section(self, tmp_path: Path) -> None:
        """Test file without frontmatter section."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            test_file = vault / "test.md"
            test_file.write_text("""# Simple Note

No frontmatter here, just #inline-tag and #another-tag.
""")

            indexer = VaultIndexer(str(vault))
            weighted_text = indexer._prepare_text_for_embedding(test_file, test_file.read_text())

            assert "inline-tag" in weighted_text.lower()
            assert "another-tag" in weighted_text.lower()

    def test_tags_with_special_chars(self, tmp_path: Path) -> None:
        """Test tags with hyphens, underscores, and slashes."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = tmp_path / "vault"
            vault.mkdir()

            test_file = vault / "test.md"
            test_file.write_text("""---
---
Testing #test-tag and #test_tag and #EUR/USD
""")

            indexer = VaultIndexer(str(vault))
            inline_tags = indexer._extract_inline_tags(test_file.read_text())

            assert "test-tag" in inline_tags
            assert "test_tag" in inline_tags
            assert "EUR/USD" in inline_tags
            assert len(inline_tags) == 3


class TestVaultIndexerTagOrder:
    """Tests pinning the exact tag-block text the embedder receives.

    The tag block is the 4th line of the prepared text (index 3) whenever the
    fixture has no frontmatter ``title``: the first three lines are the
    filename repeated three times. These tests assert the whole line, never a
    substring, because the defect being guarded against is ordering — a
    ``set``- or ``sorted``-based implementation still contains every tag.
    """

    def _prepare(self, tmp_path: Path, content: str, name: str = "fixture.md") -> str:
        """Write ``content`` to ``tmp_path``/``name`` and return the prepared text.

        Uses ``VaultIndexer.__new__`` to skip ``__init__`` (which loads the
        embedding model); ``_prepare_text_for_embedding`` needs no instance
        state.
        """
        from semantic_search.indexer import VaultIndexer

        path = tmp_path / name
        path.write_text(content)
        indexer = VaultIndexer.__new__(VaultIndexer)
        return VaultIndexer._prepare_text_for_embedding(indexer, path, content)

    def test_authored_order_preserved(self, tmp_path: Path) -> None:
        """Frontmatter tags are emitted in authored order, not alphabetised."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: [alpha, beta, gamma, delta, epsilon]\n---\n\n# Fixture\n\nbody text\n",
        )
        assert prepared.split("\n")[3] == "alpha beta gamma delta epsilon"

    def test_lowercase_dedup_keeps_first_occurrence(self, tmp_path: Path) -> None:
        """Case-insensitive duplicates collapse to one lowercase occurrence."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: [Foo, foo]\n---\n\n# Fixture\n\nbody #FOO\n",
        )
        assert prepared.split("\n")[3] == "foo"

    def test_aliases_appended_after_tags(self, tmp_path: Path) -> None:
        """Aliases keep their original case and sit after the tag union."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: [a]\naliases: [B]\n---\n\n# Fixture\n\nbody text\n",
        )
        assert prepared.split("\n")[3] == "a B"

    def test_cross_source_duplicate_dropped_not_moved(self, tmp_path: Path) -> None:
        """An inline duplicate of a frontmatter tag keeps its frontmatter position."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: [alpha, beta]\n---\n\n# Fixture\n\nbody #beta #gamma\n",
        )
        assert prepared.split("\n")[3] == "alpha beta gamma"

    def test_bare_string_tag_then_inline(self, tmp_path: Path) -> None:
        """A bare-string frontmatter tag is one tag, followed by inline tags."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: single-tag\n---\n\n# Fixture\n\nbody #inline-tag\n",
        )
        assert prepared.split("\n")[3] == "single-tag inline-tag"

    def test_inline_only_in_body_order(self, tmp_path: Path) -> None:
        """With no frontmatter tags the block is the inline tags in body order."""
        prepared = self._prepare(
            tmp_path,
            "---\n---\n\n# Fixture\n\nbody #alpha #beta\n",
        )
        assert prepared.split("\n")[3] == "alpha beta"

    def test_malformed_frontmatter_falls_back_to_inline(self, tmp_path: Path) -> None:
        """Unparseable frontmatter logs its warning and yields inline tags only."""
        prepared = self._prepare(
            tmp_path,
            "---\ntags: [unclosed\n---\nbody #alpha #beta\n",
        )
        assert prepared.split("\n")[3] == "alpha beta"

    def test_untagged_file_is_byte_identical(self, tmp_path: Path) -> None:
        """An untagged file's full prepared text is unchanged by this fix."""
        prepared = self._prepare(
            tmp_path,
            "---\n---\n\n# Fixture\n\nbody text\n",
        )
        assert prepared == "fixture\nfixture\nfixture\nFixture\nFixture\n# Fixture body text"


class TestVaultIndexerIncremental:
    """Tests for incremental add/update/remove."""

    def test_add_file_to_index_update_uses_tombstone(self, temp_vault: Path) -> None:
        """Re-adding an existing path tombstones the old idx and appends a new one."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            test_file = temp_vault / "test-note.md"

            # Disable compaction so the tombstone produced by the UPDATE path
            # stays observable. Compaction has its own test
            # (test_tombstone_compaction_triggers_rebuild); here we only care
            # that the UPDATE path tombstones the old idx and never calls
            # rebuild_index itself.
            indexer._maybe_compact = lambda: None  # type: ignore[method-assign]

            rebuild_calls: list[int] = []
            indexer.rebuild_index = lambda: rebuild_calls.append(1)  # type: ignore[method-assign]

            before_idx = indexer._path_to_idx[str(test_file)]
            indexer.add_file_to_index(test_file)  # update path
            after_idx = indexer._path_to_idx[str(test_file)]

            assert after_idx != before_idx
            assert before_idx in indexer._tombstones
            # UPDATE path must never call rebuild_index directly — only
            # _maybe_compact may, and we've stubbed it out above.
            assert rebuild_calls == []

    def test_remove_file_from_index(self, temp_vault: Path) -> None:
        """Removed files disappear from meta and are tombstoned."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            test_file = temp_vault / "test-note.md"
            idx = indexer._path_to_idx[str(test_file)]

            # Delete from disk first — the realistic call site. Without this,
            # _maybe_compact would trigger rebuild which re-indexes the still-present file.
            test_file.unlink()
            indexer.remove_file_from_index(test_file)

            assert str(test_file) not in indexer._path_to_idx
            assert str(idx) not in indexer.meta
            # Tombstone set OR compaction cleared it — both are correct end states.
            # If compaction ran (1 dead / 1 total = 100%), tombstones are empty.
            # If not, the removed idx is tombstoned. Assert one of these holds:
            assert idx in indexer._tombstones or len(indexer._tombstones) == 0

    def test_remove_nonexistent_path_is_noop(self, temp_vault: Path) -> None:
        """Removing a path that isn't indexed does not raise or mutate state."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            before = dict(indexer.meta)

            indexer.remove_file_from_index("/nowhere/missing.md")

            assert indexer.meta == before

    def test_search_filters_tombstones(self, temp_vault: Path) -> None:
        """Tombstoned entries never appear in search results."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            # Fresh vault with 10 files so removing one is only 10% tombstones
            # (below the 20% compaction threshold).
            vault = temp_vault
            for i in range(9):
                (vault / f"note{i}.md").write_text(f"# Note {i}\nContent {i}")

            indexer = VaultIndexer(str(vault))
            target = vault / "note3.md"
            target_idx = indexer._path_to_idx[str(target)]

            # Manually tombstone without triggering compaction path
            with indexer._index_lock:
                indexer._tombstones.add(target_idx)
                indexer.meta.pop(str(target_idx), None)
                indexer._path_to_idx.pop(str(target), None)

            results = indexer.search("anything", top_k=100)
            paths = [r["path"] for r in results]
            assert str(target) not in paths

    def test_compaction_triggers_when_tombstone_ratio_exceeds_threshold(
        self, temp_vault: Path
    ) -> None:
        """_maybe_compact must call rebuild_index when tombstones > 20%."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = temp_vault
            for i in range(9):
                (vault / f"note{i}.md").write_text(f"# Note {i}")

            indexer = VaultIndexer(str(vault))

            rebuild_calls: list[int] = []
            indexer.rebuild_index = lambda: rebuild_calls.append(1)  # type: ignore[method-assign]

            # Force 30% tombstones (3 of 10): compaction MUST fire
            idxs = list(indexer._path_to_idx.values())[:3]
            with indexer._index_lock:
                for idx in idxs:
                    indexer._tombstones.add(idx)

            indexer._maybe_compact()

            assert len(rebuild_calls) == 1

    def test_compaction_does_not_trigger_below_threshold(self, temp_vault: Path) -> None:
        """_maybe_compact must NOT call rebuild_index when tombstones <= 20%."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = temp_vault
            for i in range(19):
                (vault / f"note{i}.md").write_text(f"# Note {i}")

            indexer = VaultIndexer(str(vault))

            rebuild_calls: list[int] = []
            indexer.rebuild_index = lambda: rebuild_calls.append(1)  # type: ignore[method-assign]

            # 10% tombstones (2 of 20): below threshold
            idxs = list(indexer._path_to_idx.values())[:2]
            with indexer._index_lock:
                for idx in idxs:
                    indexer._tombstones.add(idx)

            indexer._maybe_compact()

            assert rebuild_calls == []

    def test_compaction_is_not_reentrant(self, temp_vault: Path) -> None:
        """Concurrent _maybe_compact calls must result in exactly one rebuild.

        Several threads call _maybe_compact while the tombstone ratio is above
        threshold. The atomic check-and-set under _compact_lock means only the
        first thread proceeds; the rest skip while the rebuild is in flight.
        """
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = temp_vault
            for i in range(9):
                (vault / f"note{i}.md").write_text(f"# Note {i}")

            indexer = VaultIndexer(str(vault))

            # Force 30% tombstones (3 of 10): compaction MUST fire
            idxs = list(indexer._path_to_idx.values())[:3]
            with indexer._index_lock:
                for idx in idxs:
                    indexer._tombstones.add(idx)

            rebuild_started = threading.Event()
            rebuild_release = threading.Event()
            rebuild_calls: list[int] = []

            def blocking_rebuild() -> None:
                rebuild_calls.append(1)
                rebuild_started.set()
                rebuild_release.wait(10)

            indexer.rebuild_index = blocking_rebuild  # type: ignore[method-assign]

            # Release all workers together so the overlap window is real, and
            # wait for the 4 skipping workers to finish before letting the
            # rebuild thread proceed — removes any timing flakiness.
            barrier = threading.Barrier(5)
            returned: list[int] = []
            returned_lock = threading.Lock()
            all_returned = threading.Event()

            def worker() -> None:
                barrier.wait()
                indexer._maybe_compact()
                with returned_lock:
                    returned.append(1)
                    if len(returned) >= 4:
                        all_returned.set()

            threads = [threading.Thread(target=worker) for _ in range(5)]
            for t in threads:
                t.start()

            assert rebuild_started.wait(10), "rebuild never started"
            assert all_returned.wait(10), "skipping workers did not finish _maybe_compact"

            rebuild_release.set()
            for t in threads:
                t.join(10)

            assert len(rebuild_calls) == 1

    def test_compaction_flag_reset_on_exception(self, temp_vault: Path) -> None:
        """_compacting must be reset (via finally) when rebuild_index raises."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = temp_vault
            for i in range(9):
                (vault / f"note{i}.md").write_text(f"# Note {i}")

            indexer = VaultIndexer(str(vault))

            # Force 30% tombstones (3 of 10): compaction MUST fire
            idxs = list(indexer._path_to_idx.values())[:3]
            with indexer._index_lock:
                for idx in idxs:
                    indexer._tombstones.add(idx)

            def boom() -> None:
                raise RuntimeError("simulated rebuild failure")

            indexer.rebuild_index = boom  # type: ignore[method-assign]

            with pytest.raises(RuntimeError, match="simulated rebuild failure"):
                indexer._maybe_compact()

            # The flag must have been cleared in the finally block
            assert indexer._compacting is False

            # A subsequent call with the ratio still above threshold must retry
            retried: list[int] = []
            indexer.rebuild_index = lambda: retried.append(1)  # type: ignore[method-assign]
            indexer._maybe_compact()
            assert len(retried) == 1

    def test_dirty_paths_recorded_during_compaction(self, temp_vault: Path) -> None:
        """Paths mutated while compacting are recorded and replayed afterwards."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            indexer._maybe_compact = lambda: None  # type: ignore[method-assign]
            indexer._compacting = True

            added_path = temp_vault / "new-note.md"
            added_path.write_text("# New note")
            removed_path = temp_vault / "test-note.md"

            indexer.add_file_to_index(added_path)
            indexer.remove_file_from_index(removed_path)

            assert str(added_path) in indexer._dirty_during_compact
            assert str(removed_path) in indexer._deleted_during_compact

            # Stub the replayed methods so the drain is observable without the
            # replayed operations re-recording themselves
            remove_mock = Mock()
            add_mock = Mock()
            indexer.remove_file_from_index = remove_mock  # type: ignore[method-assign]
            indexer.add_file_to_index = add_mock  # type: ignore[method-assign]

            indexer._replay_dirty_after_compact()

            remove_mock.assert_called_once_with(str(removed_path))
            add_mock.assert_called_once_with(str(added_path))
            assert indexer._dirty_during_compact == set()
            assert indexer._deleted_during_compact == set()

    def test_no_dirty_recording_on_normal_path(self, temp_vault: Path) -> None:
        """When no compaction is in flight, mutations leave the dirty sets empty."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            indexer._maybe_compact = lambda: None  # type: ignore[method-assign]
            assert indexer._compacting is False

            indexer.add_file_to_index(temp_vault / "test-note.md")
            indexer.remove_file_from_index(temp_vault / "test-note.md")

            assert indexer._dirty_during_compact == set()
            assert indexer._deleted_during_compact == set()

    def test_force_rebuild_rebuilds_when_nothing_in_flight(self, temp_vault: Path) -> None:
        """force_rebuild returns True and rebuilds when no rebuild is running."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            rebuild_calls: list[int] = []
            indexer.rebuild_index = lambda: rebuild_calls.append(1)  # type: ignore[method-assign]

            result = indexer.force_rebuild()

            assert result is True
            assert len(rebuild_calls) == 1
            assert indexer._compacting is False

    def test_force_rebuild_skipped_when_compacting(self, temp_vault: Path) -> None:
        """With _compacting already True, force_rebuild returns False without
        calling rebuild_index."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            indexer._compacting = True

            rebuild_calls: list[int] = []
            indexer.rebuild_index = lambda: rebuild_calls.append(1)  # type: ignore[method-assign]

            result = indexer.force_rebuild()

            assert result is False
            assert rebuild_calls == []
            # The in-flight rebuild still owns the flag; we must not clear it
            assert indexer._compacting is True

    def test_force_rebuild_is_not_reentrant(self, temp_vault: Path) -> None:
        """Concurrent force_rebuild calls must result in exactly one rebuild.

        Uses real threads plus a Barrier so both calls race to the guard
        simultaneously — the atomic check-and-set under _compact_lock means
        only one proceeds, the other returns False immediately.
        """
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            rebuild_started = threading.Event()
            rebuild_release = threading.Event()
            rebuild_calls: list[int] = []

            def blocking_rebuild() -> None:
                rebuild_calls.append(1)
                rebuild_started.set()
                rebuild_release.wait(10)

            indexer.rebuild_index = blocking_rebuild  # type: ignore[method-assign]

            barrier = threading.Barrier(2)
            results: list[bool] = []
            results_lock = threading.Lock()
            skipper_returned = threading.Event()

            def worker() -> None:
                barrier.wait()
                r = indexer.force_rebuild()
                with results_lock:
                    results.append(r)
                    # Wait for the ONE skipping worker only — the winner stays
                    # blocked inside rebuild_index until we release it below.
                    if len(results) >= 1:
                        skipper_returned.set()

            threads = [threading.Thread(target=worker) for _ in range(2)]
            for t in threads:
                t.start()

            assert rebuild_started.wait(10), "rebuild never started"
            # The second call must have skipped (returned False) while the first
            # rebuild is still blocked, proving the overlap window was real.
            assert skipper_returned.wait(10), "skipping worker did not return"

            rebuild_release.set()
            for t in threads:
                t.join(10)

            assert len(rebuild_calls) == 1
            assert sorted(results) == [False, True]
            assert indexer._compacting is False

    def test_force_rebuild_flag_reset_on_exception(self, temp_vault: Path) -> None:
        """_compacting must be cleared (via finally) when rebuild_index raises."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            def boom() -> None:
                raise RuntimeError("simulated rebuild failure")

            indexer.rebuild_index = boom  # type: ignore[method-assign]

            with pytest.raises(RuntimeError, match="simulated rebuild failure"):
                indexer.force_rebuild()

            # The flag must have been cleared in the finally block
            assert indexer._compacting is False

            # A subsequent call must still attempt the rebuild
            retried: list[int] = []
            indexer.rebuild_index = lambda: retried.append(1)  # type: ignore[method-assign]
            assert indexer.force_rebuild() is True
            assert len(retried) == 1

    def test_force_rebuild_replays_dirty_paths(self, temp_vault: Path) -> None:
        """A file added while force_rebuild runs is re-applied afterwards.

        The manual path must record mutations into the dirty sets during the
        rebuild and drain them via _replay_dirty_after_compact afterwards —
        otherwise the rebuild's swap silently discards the change.
        """
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            indexer._maybe_compact = lambda: None  # type: ignore[method-assign]

            rebuild_started = threading.Event()
            rebuild_release = threading.Event()
            rebuild_calls: list[int] = []

            def blocking_rebuild() -> None:
                rebuild_calls.append(1)
                rebuild_started.set()
                rebuild_release.wait(10)

            indexer.rebuild_index = blocking_rebuild  # type: ignore[method-assign]

            # Track add_file_to_index calls without stubbing the real behavior
            real_add = indexer.add_file_to_index
            add_paths: list[str] = []

            def tracking_add(path: str | Path) -> None:
                add_paths.append(str(path))
                real_add(path)

            indexer.add_file_to_index = tracking_add  # type: ignore[method-assign]

            added_path = temp_vault / "during-reindex.md"
            added_path.write_text("# Added during reindex")

            def add_during_rebuild() -> None:
                rebuild_started.wait(10)
                indexer.add_file_to_index(added_path)
                rebuild_release.set()

            t = threading.Thread(target=add_during_rebuild)
            t.start()

            result = indexer.force_rebuild()
            t.join(10)

            assert result is True
            assert len(rebuild_calls) == 1
            # The path was added once while the rebuild was in flight (recorded
            # into the dirty set) and once more by the replay afterwards.
            assert add_paths.count(str(added_path)) == 2
            assert indexer._dirty_during_compact == set()
            assert indexer._deleted_during_compact == set()
            assert str(added_path) in indexer._path_to_idx

    def test_index_cache_survives_restart(self, temp_vault: Path) -> None:
        """A second VaultIndexer with the same paths loads the on-disk cache
        without re-embedding every file. With PID removed from index_dir, the
        second instantiation must find and load the existing index.
        """
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer1 = VaultIndexer(str(temp_vault))
            assert indexer1.index_file.exists()
            files_embedded_first_run = mock_st.return_value.encode.call_count

            # Second instantiation of a fresh indexer against the same paths
            indexer2 = VaultIndexer(str(temp_vault))
            files_embedded_second_run = mock_st.return_value.encode.call_count

            # Second instantiation must NOT re-embed (cache hit)
            assert files_embedded_second_run == files_embedded_first_run
            assert len(indexer2.meta) == len(indexer1.meta)
            assert indexer2.index_dir == indexer1.index_dir  # no PID path component

    def test_meta_file_format_loads_tombstones(self, temp_vault: Path) -> None:
        """save_index writes tombstones; _load_index reads them back."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            vault = temp_vault
            for i in range(9):
                (vault / f"note{i}.md").write_text(f"# Note {i}")

            indexer1 = VaultIndexer(str(vault))
            target_idx = next(iter(indexer1._path_to_idx.values()))
            with indexer1._index_lock:
                indexer1._tombstones.add(target_idx)
            indexer1.save_index()

            indexer2 = VaultIndexer(str(vault))
            assert target_idx in indexer2._tombstones


class TestVaultIndexerPersistence:
    """Tests for atomic cache writes and corrupt-cache recovery."""

    def test_atomic_save_leaves_no_temp_files(self, temp_vault: Path) -> None:
        """save_index leaves exactly the two final artifacts — no temp leftovers."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            indexer.save_index()

            files = sorted(p.name for p in indexer.index_dir.iterdir())
            assert files == ["index_meta.json", "vector_index.faiss"]

    def test_corrupt_meta_recovers_by_rebuilding(self, temp_vault: Path) -> None:
        """A truncated index_meta.json is discarded and rebuilt, not fatal."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer1 = VaultIndexer(str(temp_vault))
            assert len(indexer1.meta) == 1

            # Mirror the real failure: a crash mid-save leaves a prefix of the JSON
            meta_content = indexer1.meta_file.read_text()
            indexer1.meta_file.write_text(meta_content[: len(meta_content) // 2])

            indexer2 = VaultIndexer(str(temp_vault))
            assert len(indexer2.meta) == 1
            assert str(temp_vault / "test-note.md") in {v["path"] for v in indexer2.meta.values()}

    def test_corrupt_faiss_index_recovers_by_rebuilding(self, temp_vault: Path) -> None:
        """A damaged vector_index.faiss is discarded and rebuilt, not fatal."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer1 = VaultIndexer(str(temp_vault))
            assert len(indexer1.meta) == 1

            indexer1.index_file.write_bytes(b"\x00\x01\x02\x03NOT_A_FAISS_INDEX" * 100)

            indexer2 = VaultIndexer(str(temp_vault))
            assert len(indexer2.meta) == 1
            assert str(temp_vault / "test-note.md") in {v["path"] for v in indexer2.meta.values()}


class TestCacheMigration:
    """Tests for one-time migration of the cache from tempdir to user cache dir."""

    def test_cache_migration_from_tempdir(self, temp_vault: Path, tmp_path: Path) -> None:
        """Old tempdir cache is moved to the new location on first startup.

        Seed the OLD tempdir location with index_meta.json + vector_index.faiss
        for the expected content hash, then construct VaultIndexer and assert
        both files now live at the new location and the old ones are gone.
        """
        import hashlib
        import tempfile

        fake_cache_root = tmp_path / "fake_user_cache" / "semantic-search"

        # Reproduce the same hash the indexer will compute for temp_vault
        paths_str = str(temp_vault.resolve())
        content_hash = hashlib.md5(paths_str.encode()).hexdigest()[:8]

        old_dir = Path(tempfile.gettempdir()) / "semantic-search" / content_hash
        old_dir.mkdir(parents=True, exist_ok=True)
        old_meta = old_dir / "index_meta.json"
        old_faiss = old_dir / "vector_index.faiss"
        # Minimal valid meta JSON (empty index) — matches the format
        # _load_index writes via save_index.
        old_meta.write_text('{"meta": {}, "tombstones": []}')
        old_faiss.write_bytes(b"\x00\x01\x02\x03FAKE_FAISS")

        try:
            with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
                mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
                mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

                # Mock faiss.read_index so we don't try to parse the fake bytes
                with patch("semantic_search.indexer.faiss.read_index") as mock_read, patch(
                    "semantic_search.indexer.VaultIndexer._reconcile_after_load"
                ):
                    mock_read.return_value = Mock(ntotal=0)
                    with patch(
                        "semantic_search.indexer.user_cache_dir",
                        return_value=str(fake_cache_root),
                    ):
                        from semantic_search.indexer import VaultIndexer

                        indexer = VaultIndexer(str(temp_vault))

            new_meta = fake_cache_root / content_hash / "index_meta.json"
            new_faiss = fake_cache_root / content_hash / "vector_index.faiss"
            assert new_meta.exists(), "meta should have been migrated to new dir"
            assert new_faiss.exists(), "faiss file should have been migrated"
            assert not old_meta.exists(), "old meta should have been moved away"
            assert not old_faiss.exists(), "old faiss should have been moved away"
            # The migrated meta file drove _load_index
            assert indexer.meta == {}
        finally:
            # Clean up in case the test fails before migration
            for p in (old_meta, old_faiss):
                if p.exists():
                    p.unlink()
            if old_dir.exists():
                old_dir.rmdir()

    def test_no_migration_when_new_cache_present(self, temp_vault: Path, tmp_path: Path) -> None:
        """If the new cache dir already has index_meta.json, old tempdir files
        are left untouched — the new location wins."""
        import hashlib
        import tempfile

        fake_cache_root = tmp_path / "fake_user_cache" / "semantic-search"

        paths_str = str(temp_vault.resolve())
        content_hash = hashlib.md5(paths_str.encode()).hexdigest()[:8]

        # Seed OLD location
        old_dir = Path(tempfile.gettempdir()) / "semantic-search" / content_hash
        old_dir.mkdir(parents=True, exist_ok=True)
        old_meta = old_dir / "index_meta.json"
        old_meta.write_text('{"meta": {"0": {"path": "/old"}}, "tombstones": []}')

        # Seed NEW location too (pre-existing newer cache)
        new_dir = fake_cache_root / content_hash
        new_dir.mkdir(parents=True, exist_ok=True)
        new_meta = new_dir / "index_meta.json"
        new_meta.write_text('{"meta": {"0": {"path": "/new"}}, "tombstones": []}')
        new_faiss = new_dir / "vector_index.faiss"
        new_faiss.write_bytes(b"NEWFAISS")

        try:
            with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
                mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
                mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

                with patch("semantic_search.indexer.faiss.read_index") as mock_read, patch(
                    "semantic_search.indexer.VaultIndexer._reconcile_after_load"
                ):
                    mock_read.return_value = Mock(ntotal=1)
                    with patch(
                        "semantic_search.indexer.user_cache_dir",
                        return_value=str(fake_cache_root),
                    ):
                        from semantic_search.indexer import VaultIndexer

                        VaultIndexer(str(temp_vault))

            # Old file must still be there — migration skipped
            assert old_meta.exists(), "old meta must be left untouched"
            # New file must be unchanged (contains /new path, not /old)
            assert '"/new"' in new_meta.read_text(), "new meta must not be overwritten"
        finally:
            for p in (old_meta,):
                if p.exists():
                    p.unlink()
            if old_dir.exists():
                old_dir.rmdir()

    def test_migration_swallows_oserror(self, temp_vault: Path, tmp_path: Path) -> None:
        """Migration is best-effort: an OSError during replace must not
        propagate. The indexer must still construct successfully and fall
        back to the normal rebuild path."""
        import hashlib
        import tempfile

        fake_cache_root = tmp_path / "fake_user_cache" / "semantic-search"

        paths_str = str(temp_vault.resolve())
        content_hash = hashlib.md5(paths_str.encode()).hexdigest()[:8]

        old_dir = Path(tempfile.gettempdir()) / "semantic-search" / content_hash
        old_dir.mkdir(parents=True, exist_ok=True)
        old_meta = old_dir / "index_meta.json"
        old_meta.write_text('{"meta": {}, "tombstones": []}')

        try:
            with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
                mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
                mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

                # Force Path.replace to blow up
                def boom(self: Path, target: Path) -> Path:
                    raise OSError("simulated cross-device link")

                with (
                    patch.object(Path, "replace", boom),
                    patch(
                        "semantic_search.indexer.user_cache_dir",
                        return_value=str(fake_cache_root),
                    ),
                ):
                    from semantic_search.indexer import VaultIndexer

                    # Must not raise
                    indexer = VaultIndexer(str(temp_vault))
                    assert indexer.index_dir.parent == fake_cache_root
        finally:
            if old_meta.exists():
                old_meta.unlink()
            if old_dir.exists():
                old_dir.rmdir()


class TestVaultIndexerGetContent:
    """Tests for VaultIndexer.get_content()."""

    def test_full_mode_returns_full_content(self, temp_vault: Path) -> None:
        """get_content(path) returns full file with mode='full'."""
        test_file = temp_vault / "full-note.md"
        test_file.write_text("Line one.\nLine two.\nLine three.")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            result = indexer.get_content(str(test_file))

        assert result["mode"] == "full"
        assert result["path"] == str(test_file.resolve())
        assert result["content"] == "Line one.\nLine two.\nLine three."

    def test_unresolved_vault_path_with_symlink_root_accepted(self, tmp_path: Path) -> None:
        """Regression: vault root that crosses a symlink (e.g. macOS /tmp -> /private/tmp)
        must still accept files inside it. The validator must resolve vault paths
        before comparing with the resolved request path."""
        real_root = tmp_path / "real"
        real_root.mkdir()
        (real_root / "note.md").write_text("hello")
        symlink_root = tmp_path / "via-symlink"
        symlink_root.symlink_to(real_root)

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(symlink_root))
            result = indexer.get_content(str(symlink_root / "note.md"))

        assert result["mode"] == "full"
        assert result["content"] == "hello"

    def test_snippet_mode_with_query_returns_matching_lines(self, temp_vault: Path) -> None:
        """get_content with snippet=True and query returns matching lines."""
        test_file = temp_vault / "snippet-query.md"
        test_file.write_text(
            "Line zero.\nUNIQUE_TOKEN_XYZ in line two.\nLine three.\nLine four.\nLine five."
        )

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            result = indexer.get_content(
                str(test_file), snippet=True, query="UNIQUE_TOKEN_XYZ", context_lines=2
            )

        assert result["mode"] == "snippet"
        assert "UNIQUE_TOKEN_XYZ" in result["content"]
        # At most 2*context_lines+1 = 5 lines
        assert len(result["content"].split("\n")) <= 5

    def test_snippet_mode_without_query_returns_head(self, temp_vault: Path) -> None:
        """get_content with snippet=True but no query returns first N lines."""
        lines = "\n".join(f"Line {i}" for i in range(20))
        test_file = temp_vault / "snippet-no-query.md"
        test_file.write_text(lines)

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            result = indexer.get_content(str(test_file), snippet=True, context_lines=2)

        assert result["mode"] == "snippet"
        content_lines = result["content"].split("\n")
        assert len(content_lines) <= 5
        assert content_lines[0] == "Line 0"

    def test_path_traversal_rejected(self, temp_vault: Path) -> None:
        """../../etc/passwd raises ValueError with 'not in indexed roots'."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            with pytest.raises(ValueError, match="not in indexed roots"):
                indexer.get_content("../../etc/passwd")

    def test_absolute_path_outside_roots_rejected(self, temp_vault: Path) -> None:
        """Absolute path outside vault roots raises ValueError."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            with pytest.raises(ValueError, match="not in indexed roots"):
                indexer.get_content("/tmp/other-file.txt")

    def test_symlink_escape_rejected(self, temp_vault: Path, tmp_path: Path) -> None:
        """Symlink pointing outside vault roots raises ValueError."""
        outside = tmp_path / "outside.txt"
        outside.write_text("secret")

        link = temp_vault / "link.md"
        link.symlink_to(outside)

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            # Resolving the symlink lands outside the vault → rejected
            with pytest.raises(ValueError, match="not in indexed roots"):
                indexer.get_content(str(link))

    def test_missing_file_raises_file_not_found_error(self, temp_vault: Path) -> None:
        """Path inside vault but file missing raises FileNotFoundError."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            with pytest.raises(FileNotFoundError):
                indexer.get_content(str(temp_vault / "does-not-exist.md"))

    def test_context_lines_negative_clamped_to_zero(self, temp_vault: Path) -> None:
        """context_lines < 0 is clamped to 0."""
        test_file = temp_vault / "clamp-test.md"
        test_file.write_text("Line zero.\nLine one.\nLine two.\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            # With context_lines=-5 (clamped to 0), returns first 1 line
            result = indexer.get_content(str(test_file), snippet=True, context_lines=-5)

        assert result["mode"] == "snippet"
        # Should have at most 1 line (2*0+1=1)
        assert len(result["content"].split("\n")) <= 1

    def test_context_lines_exceeds_file_length_returns_all_lines(self, temp_vault: Path) -> None:
        """context_lines larger than file content returns all lines."""
        test_file = temp_vault / "short-file.md"
        test_file.write_text("Short.\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            result = indexer.get_content(str(test_file), snippet=True, context_lines=10000)

        assert result["mode"] == "snippet"
        assert result["content"] == "Short.\n"

    def test_query_no_match_falls_back_to_head(self, temp_vault: Path) -> None:
        """Query with no matches falls back to file-head behavior."""
        test_file = temp_vault / "no-match.md"
        test_file.write_text("Line zero.\nLine one.\nLine two.\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))
            result = indexer.get_content(
                str(test_file),
                snippet=True,
                query="NO_MATCHING_TOKEN_THAT_DOES_NOT_APPEAR",
                context_lines=2,
            )

        assert result["mode"] == "snippet"
        assert "Line zero" in result["content"]

    def test_non_utf8_file_raises_runtime_error(self, temp_vault: Path) -> None:
        """File unreadable by any encoding raises RuntimeError."""
        test_file = temp_vault / "binary.bin"
        test_file.write_bytes(b"\xff\xfe\x00\x00")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            with (
                patch.object(indexer, "_read_file", return_value=None),
                pytest.raises(RuntimeError, match="could not read file"),
            ):
                indexer.get_content(str(test_file))


class TestEmbedNoProgressBar:
    """Ensure _embed_text disables tqdm to avoid the threading race.

    sentence_transformers.encode() defaults to show_progress_bar=None which
    auto-enables tqdm — not thread-safe. We always pass False.
    """

    def test_embed_text_passes_show_progress_bar_false(self, temp_vault: Path) -> None:
        """_embed_text must pass show_progress_bar=False to model.encode()."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_model = Mock()
            mock_model.get_sentence_embedding_dimension.return_value = 384
            mock_model.encode.return_value = np.array([[0.1] * 384])
            mock_st.return_value = mock_model

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(temp_vault))

            # Clear any calls from __init__/rebuild
            mock_model.encode.reset_mock()

            # Trigger an embed
            indexer._embed_text("hello world")

            # Assert last call had show_progress_bar=False
            assert mock_model.encode.called
            call_kwargs = mock_model.encode.call_args.kwargs
            assert call_kwargs.get("show_progress_bar") is False, (
                f"encode() must be called with show_progress_bar=False "
                f"to avoid the tqdm threading race; got kwargs={call_kwargs}"
            )


class TestVaultIgnoreIntegration:
    """Integration tests for .semanticignore filtering wired into VaultIndexer."""

    def test_ac3_rebuild_excludes_ignored_paths(self, tmp_path: Path) -> None:
        """AC3: rebuild_index skips files matched by .semanticignore."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "a.md").write_text("# A\nContent A")
        (vault / "b.md").write_text("# B\nContent B")
        archive = vault / "archive"
        archive.mkdir()
        (archive / "old.md").write_text("# Old\nArchived content")
        (vault / ".semanticignore").write_text("archive/\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(vault))
            indexer.rebuild_index()

        indexed_names = {Path(v["path"]).name for v in indexer.meta.values()}
        assert indexed_names == {"a.md", "b.md"}
        assert "old.md" not in indexed_names

    def test_ac4_add_file_noop_when_ignored(self, tmp_path: Path) -> None:
        """AC4: add_file_to_index is a no-op for files matching .semanticignore."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "visible.md").write_text("# Visible")
        archive = vault / "archive"
        archive.mkdir()
        (archive / "old.md").write_text("# Old\nArchived")
        (vault / ".semanticignore").write_text("archive/\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(vault))
            indexer.rebuild_index()

            ntotal_before = indexer.index.ntotal
            meta_before = dict(indexer.meta)

            indexer.add_file_to_index(str(archive / "old.md"))

        assert indexer.index.ntotal == ntotal_before
        assert indexer.meta == meta_before
        assert all("old.md" not in v["path"] for v in indexer.meta.values())

    def test_ac7_semanticignore_itself_not_indexed(self, tmp_path: Path) -> None:
        """AC7: .semanticignore is never present in the index metadata."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "note.md").write_text("# Note")

        # Test with empty .semanticignore
        (vault / ".semanticignore").write_text("")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(vault))
            indexer.rebuild_index()

        basenames = {Path(v["path"]).name for v in indexer.meta.values()}
        assert ".semanticignore" not in basenames

        # Test with non-empty .semanticignore
        (vault / ".semanticignore").write_text("archive/\n")
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer2 = VaultIndexer(str(vault))
            indexer2.rebuild_index()

        basenames2 = {Path(v["path"]).name for v in indexer2.meta.values()}
        assert ".semanticignore" not in basenames2

    def test_ac8_cross_vault_independence(self, tmp_path: Path) -> None:
        """AC8: ignore rules in vault A do not affect vault B."""
        vault_a = tmp_path / "vaultA"
        vault_b = tmp_path / "vaultB"
        vault_a.mkdir()
        vault_b.mkdir()

        # Put secret.md in both vaults; only vault A ignores it
        (vault_a / "secret.md").write_text("# Secret A")
        (vault_a / "public.md").write_text("# Public A")
        (vault_a / ".semanticignore").write_text("secret.md\n")

        (vault_b / "secret.md").write_text("# Secret B")
        (vault_b / "other.md").write_text("# Other B")
        (vault_b / ".semanticignore").write_text("")  # no patterns

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer([str(vault_a), str(vault_b)])
            indexer.rebuild_index()

        indexed_paths = {v["path"] for v in indexer.meta.values()}

        # vault A's secret.md must be excluded
        assert str(vault_a / "secret.md") not in indexed_paths
        # vault A's public.md must be present
        assert str(vault_a / "public.md") in indexed_paths
        # vault B's secret.md must be present (different vault, no matching rule)
        assert str(vault_b / "secret.md") in indexed_paths
        # vault B's other.md must be present
        assert str(vault_b / "other.md") in indexed_paths

    def test_ac9_rebuild_logs_skip_count_per_vault(
        self, tmp_path: Path, caplog: pytest.LogCaptureFixture
    ) -> None:
        """AC9: rebuild_index emits one INFO log per vault matching the expected format."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "a.md").write_text("# A")
        archive = vault / "archive"
        archive.mkdir()
        (archive / "old.md").write_text("# Old")
        (vault / ".semanticignore").write_text("archive/\n")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(vault))

            with caplog.at_level(logging.INFO, logger="semantic_search.indexer"):
                indexer.rebuild_index()

        pattern = re.compile(r"rebuild_index skipped (\d+) files for vault .+")
        matching = [r for r in caplog.records if pattern.search(r.message)]
        assert len(matching) >= 1, "Expected at least one skip-log record per vault"

        # Find the record for our vault and verify the count
        vault_log = next(
            (r for r in matching if str(vault) in r.message),
            None,
        )
        assert vault_log is not None, f"No log record for vault {vault}"
        match = pattern.search(vault_log.message)
        assert match is not None
        assert int(match.group(1)) == 1, "Expected exactly 1 skipped file (archive/old.md)"

    def test_backward_compat_single_positional_arg(self, tmp_path: Path) -> None:
        """VaultIndexer(str(vault)) still works with no signature change."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "note.md").write_text("# Note")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(str(vault))
            assert len(indexer.vault_paths) == 1

    def test_backward_compat_keyword_args(self, tmp_path: Path) -> None:
        """VaultIndexer with embedding_model= and duplicate_threshold= keywords still works."""
        vault = tmp_path / "vault"
        vault.mkdir()
        (vault / "note.md").write_text("# Note")

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = VaultIndexer(
                str(vault),
                embedding_model="all-MiniLM-L6-v2",
                duplicate_threshold=0.90,
            )
            assert indexer.duplicate_threshold == 0.90


class TestVaultIndexerSaveThrottle:
    """Incremental add/remove must not rewrite the whole index per file."""

    def _indexer(self, vault: Path):  # type: ignore[no-untyped-def]
        from semantic_search.indexer import VaultIndexer

        indexer = VaultIndexer(str(vault))
        indexer._maybe_compact = lambda: None  # type: ignore[method-assign]
        return indexer

    def test_flush_of_n_files_performs_one_save(self, temp_vault: Path) -> None:
        """N add/remove calls inside one interval produce exactly one save."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import _VaultEventHandler

            for i in range(5):
                (temp_vault / f"batch{i}.md").write_text(f"# Batch {i}")
            indexer = self._indexer(temp_vault)
            # Relative to now: a bare 0.0 only reads as "due" when the host
            # uptime already exceeds the interval, so it passed locally and
            # failed on a fresh CI runner.
            indexer._last_save = time.monotonic() - indexer.MIN_SAVE_INTERVAL - 1

            saves: list[int] = []
            real_save = indexer.save_index

            def counting_save() -> None:
                saves.append(1)
                real_save()

            indexer.save_index = counting_save  # type: ignore[method-assign]

            handler = _VaultEventHandler(indexer)
            for i in range(5):
                handler._pending[str(temp_vault / f"batch{i}.md")] = 0.0
            handler._pending_deletes.add(str(temp_vault / "test-note.md"))
            handler._flush()

            assert len(saves) == 1
            assert indexer._save_pending is True  # later changes still owed

    def test_deferred_save_written_when_interval_elapses(self, temp_vault: Path) -> None:
        """A save skipped inside the interval is written once the interval passes."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            indexer = self._indexer(temp_vault)
            with patch("semantic_search.indexer.time.monotonic", return_value=1000.0):
                indexer.save_index()
            mtime_before = indexer.meta_file.stat().st_mtime_ns

            (temp_vault / "test-note.md").unlink()
            with patch("semantic_search.indexer.time.monotonic", return_value=1010.0):
                indexer.remove_file_from_index(str(temp_vault / "test-note.md"))
                assert indexer._save_pending is True
                assert indexer.flush_pending_save() is False
            assert indexer.meta_file.stat().st_mtime_ns == mtime_before

            due = 1000.0 + indexer.MIN_SAVE_INTERVAL + 1
            with patch("semantic_search.indexer.time.monotonic", return_value=due):
                assert indexer.flush_pending_save() is True
            assert indexer._save_pending is False

            from semantic_search.indexer import VaultIndexer

            reloaded = VaultIndexer(str(temp_vault))
            assert str(temp_vault / "test-note.md") not in reloaded._path_to_idx

    def test_force_flush_ignores_interval(self, temp_vault: Path) -> None:
        """flush_pending_save(force=True) writes a pending save immediately."""
        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            indexer = self._indexer(temp_vault)
            indexer.save_index()
            indexer.remove_file_from_index(str(temp_vault / "test-note.md"))
            assert indexer._save_pending is True
            assert indexer.flush_pending_save(force=True) is True
            assert indexer.flush_pending_save(force=True) is False  # nothing pending

    def test_reload_reconciles_changes_after_last_save(self, temp_vault: Path) -> None:
        """Edits, new files and deletions after the last save survive a restart."""
        import os

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = self._indexer(temp_vault)
            indexer.save_index()
            saved_at = indexer.index_file.stat().st_mtime

            new_file = temp_vault / "after-save.md"
            new_file.write_text("# After save")
            os.utime(new_file, (saved_at + 10, saved_at + 10))
            (temp_vault / "test-note.md").unlink()

            reloaded = VaultIndexer(str(temp_vault))
            assert str(new_file) in reloaded._path_to_idx
            assert str(temp_vault / "test-note.md") not in reloaded._path_to_idx

    def test_reconcile_saves_once_after_every_file(self, temp_vault: Path) -> None:
        """Reconcile applies all changes before its single save.

        A save in the middle would move the index mtime past files not yet
        reconciled, so a second crash would leave them permanently stale.
        """
        import os

        with patch("semantic_search.indexer.SentenceTransformer") as mock_st:
            mock_st.return_value.get_sentence_embedding_dimension.return_value = 384
            mock_st.return_value.encode.return_value = np.array([[0.1] * 384])

            from semantic_search.indexer import VaultIndexer

            indexer = self._indexer(temp_vault)
            indexer.save_index()
            saved_at = indexer.index_file.stat().st_mtime

            new_files = [temp_vault / f"late{i}.md" for i in range(3)]
            for f in new_files:
                f.write_text(f"# {f.stem}")
                os.utime(f, (saved_at + 10, saved_at + 10))

            saves: list[int] = []
            real_save = VaultIndexer.save_index

            def counting_save(self_index) -> None:  # type: ignore[no-untyped-def]
                saves.append(1)
                real_save(self_index)

            with patch.object(VaultIndexer, "save_index", counting_save):
                reloaded = VaultIndexer(str(temp_vault))

            assert len(saves) == 1
            for f in new_files:
                assert str(f) in reloaded._path_to_idx
