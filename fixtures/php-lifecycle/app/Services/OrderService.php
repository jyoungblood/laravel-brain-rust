<?php
namespace App\Services;
use App\Models\User;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
class OrderService {
    public function load() {
        $users = User::query()->get();
        foreach ($users as $user) { User::find($user->id); }
        Cache::get('orders:count');
        DB::select('SELECT count(*) FROM posts');
        return count($users);
    }
}
