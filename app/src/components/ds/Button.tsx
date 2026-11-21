import type { ButtonHTMLAttributes, ReactNode } from 'react';

interface Props extends ButtonHTMLAttributes<HTMLButtonElement> {
  primary?: boolean;
  ghost?: boolean;
  small?: boolean;
  large?: boolean;
  locked?: boolean;
  icon?: ReactNode;
}

export function Button({ primary, ghost, small, large, locked, icon, className = '', children, type = 'button', ...props }: Props) {
  const classes = ['btn', primary && 'primary', ghost && 'ghost', small && 'sm', large && 'lg', locked && 'locked', className].filter(Boolean).join(' ');
  return <button type={type} className={classes} {...props}>{icon}{children}</button>;
}
