"""Generate the Rust runtime's offline PostgreSQL upgrade plan from this checkout."""

import io
import json
import sys
from pathlib import Path
from unittest.mock import patch

from alembic.migration import MigrationContext
from alembic.operations import Operations
from alembic.script import ScriptDirectory

from paurubot.db.base import Base
from paurubot.db.migrate import alembic_config


def render():
    directory = ScriptDirectory.from_config(alembic_config())
    plan = []
    for rev in reversed(list(directory.walk_revisions())):
        assert not rev.dependencies
        parents = rev.down_revision or ()
        stream = io.StringIO()
        context = MigrationContext.configure(
            url="postgresql+asyncpg://",
            opts={
                "target_metadata": Base.metadata,
                "as_sql": True,
                "literal_binds": True,
                "output_buffer": stream,
            },
        )
        with Operations.context(context):
            if rev.revision == "0004":
                # The only data-dependent Python loop is handled by Rust inside this step.
                with patch("alembic.op.get_bind") as bind:
                    bind.return_value.execute.return_value = []
                    rev.module.upgrade()
                    bind.return_value.execute.assert_called_once()
            else:
                rev.module.upgrade()
        sql = "\n".join(line.rstrip() for line in stream.getvalue().strip().splitlines())
        plan.append(
            dict(id=rev.revision, parents=[parents] if isinstance(parents, str) else list(parents), sql=sql)
        )
    return json.dumps(plan, ensure_ascii=False, indent=2) + "\n"


if __name__ == "__main__":
    path = Path(__file__).resolve().parents[1] / "rust/server/src/migrations.json"
    content = render()
    if "--check" in sys.argv:
        if path.read_text() != content:
            raise SystemExit("Regenerate Rust migrations with python scripts/rust_migrations.py")
    else:
        path.write_text(content)
