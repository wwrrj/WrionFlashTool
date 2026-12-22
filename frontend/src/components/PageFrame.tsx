import type { ReactNode } from 'react';

interface PageFrameProps {
  title: string;
  description?: string;
  children: ReactNode;
  /** 正文右侧的说明栏，一般放手机示意图。 */
  aside?: ReactNode;
  /** 左下角次要操作（返回等）。 */
  secondary?: ReactNode;
  /** 右下角主操作。 */
  primary?: ReactNode;
  /** 底栏提示文字，例如为什么不能继续。 */
  hint?: ReactNode;
  /** 标题右侧的小操作（例如日志入口）。 */
  headAction?: ReactNode;
}

export function PageFrame({ title, description, children, aside, secondary, primary, hint, headAction }: PageFrameProps) {
  return (
    <main className="page">
      <div className="page-scroll">
        <div className={`page-inner ${aside ? 'with-aside' : ''}`}>
          <div className="page-main">
            <div className="page-head">
              <div className="page-head-top"><h1>{title}</h1>{headAction}</div>
              {description && <p>{description}</p>}
            </div>
            {children}
          </div>
          {aside && <aside className="page-aside">{aside}</aside>}
        </div>
      </div>
      {(secondary || primary || hint) && (
        <footer className="page-foot">
          <div className="foot-left">{secondary}</div>
          <div className="foot-right">{hint && <span className="foot-hint">{hint}</span>}{primary}</div>
        </footer>
      )}
    </main>
  );
}
