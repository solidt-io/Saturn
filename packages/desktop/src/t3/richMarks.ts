// Adapted from T3 Code richTextDoc.ts, MIT. See LICENSE-T3.
import { InputRule, markInputRule } from "@tiptap/core";
import type { MarkType } from "@tiptap/pm/model";
import type { EditorState } from "@tiptap/pm/state";
import { Bold, starInputRegex as boldStarInputRegex } from "@tiptap/extension-bold";
import { Italic, starInputRegex } from "@tiptap/extension-italic";
import { Strike, inputRegex as strikeInputRegex } from "@tiptap/extension-strike";
const MARKDOWN_SOURCE_MARK = "markdownSource";
function touchesMarkdownSource(state: EditorState, from: number, to: number): boolean {
  const type = state.schema.marks[MARKDOWN_SOURCE_MARK];
  if (!type) return false;
  if (from < to) return state.doc.rangeHasMark(from, to, type);
  const $pos = state.doc.resolve(from);
  return [$pos.nodeBefore, $pos.nodeAfter].some((node) => node && type.isInSet(node.marks));
}

// Code permits nested emphasis, so Tiptap's exclusion check cannot protect literal delimiters.
function markInputRuleOutsideCode(find: RegExp, type: MarkType) {
  const rule = markInputRule({ find, type });
  return new InputRule({
    find,
    handler: (props) => {
      const { state, range, match } = props;
      const code = state.schema.marks.code;
      const content = match[match.length - 1] ?? "";
      const textStart = range.from + match[0].indexOf(content);
      const textEnd = textStart + content.length;
      if (touchesMarkdownSource(state, range.from, range.to)) return null;
      // CommonMark, and pasted text, leave delimiters that touch whitespace inside literal.
      if (/^\s|\s$/.test(content)) return null;
      if (
        code &&
        (state.doc.rangeHasMark(range.from + match[0].search(/\S/), textStart, code) ||
          state.doc.rangeHasMark(textEnd, state.selection.from, code))
      ) {
        return null;
      }
      return rule.handler(props);
    },
  });
}
/**
 * The composer writes italic and bold as `*text*` and `**text**`, so it keeps
 * only the `*` shortcuts. Tiptap's `_` rules fire on identifiers like
 * `node_modules` or `__init__` and format back to an earlier underscore.
 */
export const ComposerItalicExtension = Italic.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(starInputRegex, this.type)];
  },
});

export const ComposerBoldExtension = Bold.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(boldStarInputRegex, this.type)];
  },
});

export const ComposerStrikeExtension = Strike.extend({
  addInputRules() {
    return [markInputRuleOutsideCode(strikeInputRegex, this.type)];
  },
});
