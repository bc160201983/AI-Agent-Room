import { createContext, memo, useContext, useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import Markdown, { defaultUrlTransform } from 'react-markdown';
import type { Components, ExtraProps } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import type { Element, Root } from 'hast';
import { ArrowUpRight, Check, Copy, FileText, Image } from 'lucide-react';
import { fileReference, LineRange } from '../references';

export const ProjectPreview = createContext<((path:string, lines?:LineRange) => void) | null>(null);

function textOf(node: Element): string {
  return node.children.map(child => child.type === 'text' ? child.value :
    child.type === 'element' ? textOf(child) : '').join('');
}

function elements(node: Element) {
  return node.children.filter((child): child is Element => child.type === 'element');
}

// Use the header as a label when the same cells stack in a narrow answer card.
// Longer evidence columns get more space than short labels and metrics.
function layoutTable(table: Element) {
  const [headers, ...rows] = elements(table).flatMap(elements).map(elements);
  if (!headers?.length) return;
  const weights = headers.map((header,i) => {
    const label = textOf(header);
    let total = 0;
    for (const row of rows) {
      if (!row[i]) continue;
      row[i].properties['data-column'] = label;
      total += textOf(row[i]).length;
    }
    return Math.max(1, Math.min(2.6, Math.sqrt(total / Math.max(rows.length,1) / 50)));
  });
  const sum = weights.reduce((a,b)=>a+b,0);
  headers.forEach((header,i)=>{
    header.properties.scope = 'col';
    header.properties.style = 'width:' + (100*weights[i]/sum) + '%';
  });
}

function formatAnswer() {
  function visit(node: Root | Element, insideLink = false) {
    node.children.forEach((child,index) => {
      if (child.type === 'element') {
        if (child.tagName === 'table') layoutTable(child);
        // A linked image has one destination. Use its alt text inside the outer link.
        if (insideLink && child.tagName === 'img') {
          node.children[index] = {type:'text',value:String(child.properties.alt || 'Image')};
        } else {
          visit(child, insideLink || child.tagName === 'a');
        }
      } else if (child.type === 'raw' && /^<br\s*\/?\s*>$/i.test(child.value)) {
        node.children[index] = {type:'element',tagName:'br',properties:{},children:[]};
      }
    });
  }
  return (tree: Root) => visit(tree);
}

function CodeBlock({node}: ExtraProps) {
  const [copied, setCopied] = useState('');
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(''), 1500);
    return () => window.clearTimeout(timer);
  }, [copied]);
  if (!node) return null;
  const code = textOf(node).replace(/\n$/, '');
  const language = String(elements(node)[0]?.properties.className || '').replace(/^language-/, '');
  async function copy() {
    try {
      await navigator.clipboard.writeText(code);
      setCopied('Copied');
    } catch { setCopied('Copy failed'); }
  }
  return <div className="md-code">
    <div><span>{language || 'code'}</span>
      <button type="button" onClick={copy} aria-label="Copy code">
        {copied === 'Copied' ? <Check size={14}/> : <Copy size={14}/>}{copied || 'Copy'}
      </button>
    </div>
    <pre tabIndex={0}><code>{code}</code></pre>
  </div>;
}

function Reference({href='', children}: {href?: string; children?: ReactNode}) {
  const preview = useContext(ProjectPreview);
  if (/^https?:\/\//i.test(href)) {
    return <a href={href} title={href} target="_blank" rel="noopener noreferrer">
      {children}<ArrowUpRight size={12} aria-hidden="true"/>
    </a>;
  }
  const ref = fileReference(href);
  if (!ref || !preview) return <>{children}</>;
  const Icon = /\.(png|jpe?g|webp)$/i.test(ref.path) ? Image : FileText;
  const label = !children || (typeof children === 'string' && /^(file:|[a-z]:[\\/]|\/)/i.test(children))
    ? ref.path.split('/').at(-1) : children;
  return <button className="md-file" type="button" title={href}
    onClick={() => preview(ref.path,ref.lines)}>
    <Icon size={13} aria-hidden="true"/>{label}
  </button>;
}

const components: Components = {
  pre: CodeBlock,
  table({node, children}) {
    const head = node && elements(node)[0];
    const row = head && elements(head)[0];
    const count = row ? elements(row).length : 0;
    return <div className="md-table" tabIndex={0} role="region" aria-label="Response table">
      <table style={{minWidth:count * 132}}>{children}</table>
    </div>;
  },
  td({children, node, ...props}) {
    return <td {...props}><div>{children}</div></td>;
  },
  a({href,children}) {
    return <Reference href={href}>{children}</Reference>;
  },
  img({src,alt}) {
    // Never fetch images just because a model mentioned one.
    return <Reference href={typeof src === 'string' ? src : ''}>{alt || 'Image'}</Reference>;
  },
};

export const MarkdownView = memo(function MarkdownView({text}: {text:string}) {
  return <div className="markdown text-sm">
    <Markdown remarkPlugins={[remarkGfm]} rehypePlugins={[formatAnswer]} components={components}
      urlTransform={url => /^(?:file:\/\/\/|[a-z]:(?:\/|%5C))/i.test(url) ? url : defaultUrlTransform(url)}
      skipHtml>{text}</Markdown>
  </div>;
});
