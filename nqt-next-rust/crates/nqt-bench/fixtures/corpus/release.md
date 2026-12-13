# Release checklist

Rollback děláme přes blue slot, aby uživatelé nepřišli o rozpracované formuláře. Keep the older slot available until the new deployment passes the smoke test.

Do not run schema migrations until the database snapshot finishes.
