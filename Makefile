# Bumps the patch version of delta-mdcat and commits it.
bump-version:
	next=$$(sed -n 's/^version = "\(.*\)"/\1/p' pulldown-cmark-mdcat/Cargo.toml | head -n1 | awk -F. '{print $$1"."$$2"."$$3+1}') && \
	perl -pi -e 'if (!$$d && s/^version = "[^"]+"/version = "'$$next'"/) { $$d = 1 }' pulldown-cmark-mdcat/Cargo.toml && \
	perl -pi -e 's/(package = "delta-mdcat", version = "=)[^"]+"/$${1}'$$next'"/' Cargo.toml && \
	cargo build -p delta-mdcat && \
	git commit -m "delta-mdcat v$$next" pulldown-cmark-mdcat/Cargo.toml Cargo.toml Cargo.lock

# Runs the Publish workflow on GitHub: tests, then publishing delta-mdcat from main to crates.io.
publish:
	gh workflow run publish.yml --ref main

.PHONY: bump-version publish
