import { useState } from 'react'
import { supabase } from '@/lib/supabase'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'

const MIN_PASSWORD_LENGTH = 6

export function SetNewPasswordForm({ onDone }: { onDone: () => void }) {
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault()
    setError('')

    if (password.length < MIN_PASSWORD_LENGTH) {
      setError(`Password must be at least ${MIN_PASSWORD_LENGTH} characters.`)
      return
    }
    if (password !== confirm) {
      setError('Passwords do not match.')
      return
    }

    setLoading(true)
    try {
      const { error } = await supabase.auth.updateUser({ password })
      if (error) {
        setError(error.message)
      } else {
        onDone()
      }
    } catch (err) {
      console.error('Password update failed', err)
      setError('Something went wrong. Please try again.')
    }
    setLoading(false)
  }

  return (
    <div className="w-full max-w-md mx-auto p-6">
      <div className="flex flex-col items-center gap-1.5 mb-9">
        <span className="font-serif text-4xl font-semibold italic leading-none text-foreground">
          Agon
        </span>
        <span className="text-sm text-muted-foreground">Choose a new password</span>
      </div>

      <form className="space-y-3.5" onSubmit={handleSubmit}>
        <div className="space-y-1.5">
          <Label htmlFor="new-password" className="pl-0.5 text-[13px] font-bold text-foreground/85">
            New password
          </Label>
          <Input
            id="new-password"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="••••••••"
            autoComplete="new-password"
            required
            className="h-12 rounded-2xl px-3.5 text-[15px] font-medium"
          />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="confirm-password" className="pl-0.5 text-[13px] font-bold text-foreground/85">
            Confirm password
          </Label>
          <Input
            id="confirm-password"
            type="password"
            value={confirm}
            onChange={(e) => setConfirm(e.target.value)}
            placeholder="••••••••"
            autoComplete="new-password"
            required
            className="h-12 rounded-2xl px-3.5 text-[15px] font-medium"
          />
        </div>

        {error && <div className="text-sm text-destructive">{error}</div>}

        <Button type="submit" disabled={loading} shape="pill" size="lg" className="w-full">
          {loading ? 'Saving...' : 'Update password'}
        </Button>
      </form>
    </div>
  )
}
