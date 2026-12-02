import { useState } from 'react'
import { supabase } from '@/lib/supabase'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

export function ForgotPasswordForm({ onBack }: { onBack: () => void }) {
  const [email, setEmail] = useState('')
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [sent, setSent] = useState(false)

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault()
    setLoading(true)
    setError('')

    try {
      // The recovery link returns to the app origin; supabase-js picks the
      // recovery session out of the URL and emits PASSWORD_RECOVERY.
      const { error } = await supabase.auth.resetPasswordForEmail(email, {
        redirectTo: window.location.origin,
      })
      if (error) {
        setError(error.message)
      } else {
        setSent(true)
      }
    } catch (err) {
      console.error('Password reset request failed', err)
      setError('Authentication service not configured. Please add your Supabase credentials.')
    }

    setLoading(false)
  }

  return (
    <div className="w-full max-w-md mx-auto p-6">
      <div className="flex flex-col items-center gap-1.5 mb-9">
        <span className="font-serif text-4xl font-semibold italic leading-none text-foreground">
          Agon
        </span>
        <span className="text-sm text-muted-foreground">Reset your password</span>
      </div>

      {sent ? (
        <div className="space-y-5 text-center">
          <p className="text-[15px] text-foreground">
            If an account exists for <strong>{email}</strong>, we&apos;ve sent a link to reset your
            password. Check your inbox.
          </p>
          <Button type="button" variant="outline" shape="pill" size="lg" className="w-full" onClick={onBack}>
            Back to sign in
          </Button>
        </div>
      ) : (
        <form className="space-y-3.5" onSubmit={handleSubmit}>
          <p className="text-sm text-muted-foreground">
            Enter your email and we&apos;ll send you a link to choose a new password.
          </p>
          <div className="space-y-1.5">
            <Label htmlFor="reset-email" className="pl-0.5 text-[13px] font-bold text-foreground/85">
              Email
            </Label>
            <Input
              id="reset-email"
              type="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder="you@example.com"
              required
              className="h-12 rounded-2xl px-3.5 text-[15px] font-medium"
            />
          </div>

          {error && <div className="text-sm text-destructive">{error}</div>}

          <div className="flex gap-2.5 pt-0.5">
            <Button type="submit" disabled={loading} shape="pill" size="lg" className="flex-1">
              {loading ? 'Sending...' : 'Send reset link'}
            </Button>
            <Button type="button" variant="outline" shape="pill" size="lg" className="flex-1" onClick={onBack}>
              Back
            </Button>
          </div>
        </form>
      )}
    </div>
  )
}
