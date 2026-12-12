import defaultMdxComponents from 'fumadocs-ui/mdx';
import { ImageZoom } from 'fumadocs-ui/components/image-zoom';
import { Tab, Tabs } from 'fumadocs-ui/components/tabs';
import type { MDXComponents } from 'mdx/types';
import type { ImgHTMLAttributes } from 'react';
import { docsAssetUrl } from '@/lib/shared';
import { DocumentationCodeBlock, InstallationStep } from './installation-commands';

function DocumentationImage(props: ImgHTMLAttributes<HTMLImageElement>) {
  const Image = defaultMdxComponents.img;
  const src = typeof props.src === 'string' && props.src.startsWith('/')
    ? docsAssetUrl(props.src)
    : props.src;
  return (
    <ImageZoom src={typeof src === 'string' ? src : undefined} alt={props.alt ?? ''}>
      <Image {...props} src={src} alt={props.alt ?? ''} />
    </ImageZoom>
  );
}

export function getMDXComponents(components?: MDXComponents) {
  return {
    ...defaultMdxComponents,
    pre: DocumentationCodeBlock,
    InstallationStep,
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
