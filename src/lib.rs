mod checks;
mod compose;
mod editor;
mod ports;
mod sidebar;
mod yaml;

use compose::Stack;
use openidea_plugin::{
    Context, Diagnostic, Error, Invocation, Location, Plugin, Position, Range, RelatedInformation,
    Severity,
    diagnostics::DiagnosticsProvider,
    host,
    hover::{Hover, HoverProvider},
    language_features::{Highlight, LanguageFeatures},
    providers::{CodeAction, CompletionItem, Document, Providers},
    register_plugin,
};

#[derive(Default)]
struct Helper {
    view: sidebar::State,
    native_inline_lists: bool,
}

register_plugin!(
    Helper,
    diagnostics,
    providers,
    hover,
    language_features,
    views
);

fn chinese() -> bool {
    host::locale().split('-').next() == Some("zh")
}

impl Plugin for Helper {
    fn activate(&mut self, ctx: &Context) -> Result<(), Error> {
        // OpenIDEA 0.1.63 added quoted and inline Compose list completion.
        self.native_inline_lists = ctx.api_version != "1.25";
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        _: Option<&str>,
    ) -> Result<Option<String>, Error> {
        if id != "show" {
            return Err(Error::Invalid("Unknown Compose command".into()));
        }
        self.view.show(ctx)?;
        Ok(None)
    }
}

impl DiagnosticsProvider for Helper {
    fn diagnostics(&mut self, doc: &Document) -> Vec<Diagnostic> {
        // The YAML editor owns syntax errors. Incomplete edits should not light
        // up the rest of the file with missing-service warnings.
        let Ok(stack) = Stack::read(&doc.path, &doc.text) else {
            return vec![];
        };
        checks::review(&stack, "", chinese())
            .issues
            .into_iter()
            .map(|issue| {
                let mut diagnostic =
                    Diagnostic::new(issue.range, Severity::Warning, issue.message).code(issue.code);
                if let Some((name, range)) = issue.other {
                    diagnostic.related.push(RelatedInformation {
                        location: Location {
                            path: doc.path.clone(),
                            range,
                        },
                        message: name,
                    });
                }
                diagnostic
            })
            .collect()
    }
}

impl Providers for Helper {
    fn completion(&mut self, doc: &Document, at: Position, _: Option<&str>) -> Vec<CompletionItem> {
        editor::complete(doc, at, self.native_inline_lists).unwrap_or_default()
    }

    fn code_actions(&mut self, doc: &Document, selection: Range) -> Vec<CodeAction> {
        editor::fix(doc, selection).into_iter().collect()
    }

    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        let Ok(stack) = Stack::read(&doc.path, &doc.text) else {
            return vec![];
        };
        stack
            .definition(at)
            .map(|range| Location {
                path: doc.path.clone(),
                range,
            })
            .into_iter()
            .collect()
    }
}

impl HoverProvider for Helper {
    fn hover(&mut self, doc: &Document, at: Position) -> Option<Hover> {
        let stack = Stack::read(&doc.path, &doc.text).ok()?;
        editor::hover(&stack, at, chinese())
    }
}

impl LanguageFeatures for Helper {
    fn document_highlights(&mut self, doc: &Document, at: Position) -> Vec<Highlight> {
        let Ok(stack) = Stack::read(&doc.path, &doc.text) else {
            return vec![];
        };
        let Some((symbol, declaration)) = stack.symbol(at) else {
            return editor::port_highlights(&stack, at);
        };
        let mut positions = std::collections::BTreeSet::new();
        for s in stack.services.values() {
            positions.extend(
                s.references()
                    .filter(|r| r.matches(symbol))
                    .map(|r| r.range),
            );
        }
        if positions.is_empty() {
            return vec![];
        }
        positions.insert(declaration);
        positions
            .into_iter()
            .map(|range| Highlight {
                kind: if range == declaration {
                    "write"
                } else {
                    "read"
                }
                .into(),
                range,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reference;
