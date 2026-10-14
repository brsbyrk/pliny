import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import rehypeRaw from 'rehype-raw';
import rehypeSanitize from 'rehype-sanitize';

/** Source types whose stored content is authored as Markdown. */
const MARKDOWN_SOURCES = new Set(['github', 'reddit']);

/**
 * True when the content starts with an HTML tag, so it should be parsed as HTML
 * rather than shown as literal text. Matches a known opening tag at the start;
 * prose that merely contains "<" does not qualify.
 */
function looksLikeHtml(content: string): boolean {
  return /^\s*<(?:!doctype|html|head|body|div|p|h[1-6]|ul|ol|li|table|thead|tbody|section|article|pre|code|blockquote|img|a|span|figure|details|summary|br|hr)\b/i.test(
    content,
  );
}

/**
 * Render an entry's stored content in the format it was written in: Markdown
 * for Markdown sources (GitHub/Reddit READMEs), sanitized HTML for HTML-ish
 * content, and pre-wrapped plain text otherwise.
 */
export function ContentBody({ content, sourceType }: { content: string; sourceType: string }) {
  const renderAsMarkup = looksLikeHtml(content) || MARKDOWN_SOURCES.has(sourceType);

  if (renderAsMarkup) {
    return (
      <div className="content-rendered">
        <ReactMarkdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeRaw, rehypeSanitize]}>
          {content}
        </ReactMarkdown>
      </div>
    );
  }

  return <div className="whitespace-pre-wrap break-words">{content}</div>;
}
