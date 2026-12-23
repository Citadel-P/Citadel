import defaultMdxComponents from 'fumadocs-ui/mdx';
import { ImageZoom } from 'fumadocs-ui/components/image-zoom';
import { Tab, Tabs } from 'fumadocs-ui/components/tabs';
import type { MDXComponents } from 'mdx/types';
import type { ImgHTMLAttributes } from 'react';
import { GUIDE_SCREENSHOT_SCALE, MIN_SCREENSHOT_WIDTH } from '../../scripts/screenshot-output.mjs';
import { docsAssetUrl } from '@/lib/shared';
import { DocumentationCodeBlock, InstallationStep } from './installation-commands';
import { Mermaid } from './mermaid';

function DocumentationImage(props: ImgHTMLAttributes<HTMLImageElement>) {
  const Image = defaultMdxComponents.img;
  const src = typeof props.src === 'string' && props.src.startsWith('/')
    ? docsAssetUrl(props.src)
    : props.src;
  // MDX passes local images as static imports. Full-page README captures are 1x at the minimum width.
  const width = typeof src === 'object' && 'width' in src ? src.width : undefined;
  const previewWidth = typeof width === 'number' && width > MIN_SCREENSHOT_WIDTH
    ? width / GUIDE_SCREENSHOT_SCALE
    : undefined;
  return (
    <ImageZoom src={typeof src === 'string' ? src : undefined} alt={props.alt ?? ''}>
      <Image
        {...props}
        src={src}
        alt={props.alt ?? ''}
        style={previewWidth ? { maxWidth: `min(100%, ${previewWidth}px)`, ...props.style } : props.style}
      />
    </ImageZoom>
  );
}

export function getMDXComponents(components?: MDXComponents) {
  return {
    ...defaultMdxComponents,
    pre: DocumentationCodeBlock,
    InstallationStep,
    Mermaid,
    Tab,
    Tabs,
    img: DocumentationImage,
    ...components,
  } satisfies MDXComponents;
}

export const useMDXComponents = getMDXComponents;

declare global {
  type MDXProvidedComponents = ReturnType<typeof getMDXComponents>;
}
